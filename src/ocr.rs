use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use rig_core::{
    ErrorKind, ProviderError,
    completion::{CompletionRequest, FinishReason, message::UserContent},
    message::{DocumentSourceKind, Image, ImageDetail, ImageMediaType, StopReason},
    providers::openai,
};

use crate::settings::Preset;

const TEMPERATURE: f64 = 0.5;
const INCOMPLETE: &str = "OCR response incomplete; check the model and retry";

fn preamble(preset: Preset) -> String {
    let format = match preset {
        Preset::Text => "Return only the visible text as plain text, preserving line breaks.",
        Preset::Markdown => {
            "Return only the visible text as Markdown, preserving headings, lists and emphasis."
        }
        Preset::Code => {
            "Return only the visible code, preserving indentation, punctuation and line breaks. Do not add code fences."
        }
        Preset::Table => {
            "Return only the visible table as a Markdown table, preserving row and column order and empty cells."
        }
    };
    format!("Transcribe the image. Do not translate, correct or explain the content. {format}")
}

fn request_error(error: ProviderError) -> anyhow::Error {
    // Do not forward provider bodies or URLs into the UI's error chain.
    if let Some(status) = error.provider_response_status() {
        if status.is_success() {
            return anyhow!("OCR model rejected the request; check --model and vision support");
        }
        if status.is_server_error() || status.as_u16() == 429 {
            return anyhow!("OCR server returned HTTP {status}; retry later");
        }
        return anyhow!("OCR server returned HTTP {status}; check --model and --url");
    }
    match error.kind() {
        ErrorKind::Http | ErrorKind::Url => {
            anyhow!("Could not connect to the OCR server; check --url and start the server")
        }
        ErrorKind::Timeout => {
            anyhow!("OCR request timed out; check the server or increase --timeout")
        }
        _ if matches!(error, ProviderError::Truncated) => anyhow!(INCOMPLETE),
        _ => anyhow!("Invalid OCR server response; check --model and vision support"),
    }
}

fn refused(raw: &serde_json::Value) -> bool {
    // Rig folds refusals into text and takes the first choice with index zero or absent.
    let Some(choice) = raw["choices"].as_array().and_then(|choices| {
        choices
            .iter()
            .find(|choice| choice["index"].as_u64().unwrap_or(0) == 0)
    }) else {
        return false;
    };
    let message = &choice["message"];
    let content = &message["content"];
    message["refusal"].is_string()
        || content["type"] == "refusal"
        || content
            .as_array()
            .is_some_and(|parts| parts.iter().any(|part| part["type"] == "refusal"))
}

pub async fn perform_ocr(
    url: &str,
    model: &str,
    png_bytes: &[u8],
    timeout: Duration,
    preset: Preset,
) -> Result<String> {
    let png_bytes = png_bytes.to_vec();
    let base64_str = tokio::task::spawn_blocking(move || {
        base64::engine::general_purpose::STANDARD.encode(png_bytes)
    })
    .await
    .context("Could not prepare the image for OCR")?;

    let client = openai::OpenAIConfig::new("").with_base_url(url).client();

    let image = Image {
        data: DocumentSourceKind::base64(base64_str),
        media_type: Some(ImageMediaType::PNG),
        detail: Some(ImageDetail::Auto),
        ..Default::default()
    };

    let response = tokio::time::timeout(
        timeout,
        client.chat(model).call(
            CompletionRequest::new(UserContent::Image(image))
                .preamble(preamble(preset))
                .temperature(TEMPERATURE),
        ),
    )
    .await
    .with_context(|| {
        format!(
            "OCR request timed out after {} seconds; check your server or increase --timeout",
            timeout.as_secs_f64()
        )
    })?
    .map_err(request_error)?;

    // Rig also reports Stop when the server omitted the finish reason.
    match response.stop() {
        StopReason::Stop if response.finish_reason() == Some(FinishReason::Stop) => {
            if refused(&response.raw) {
                bail!("OCR model refused the request; check the selection or model");
            }
            Ok(response.text())
        }
        StopReason::Length => bail!(
            "OCR output hit the token limit; select a smaller area or increase the model output limit"
        ),
        StopReason::Error(_) if response.finish_reason() == Some(FinishReason::ContentFilter) => {
            bail!("OCR response filtered by the server; check the selection or model")
        }
        _ => bail!(INCOMPLETE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn completion(reason: &str) -> Value {
        json!({
            "id": "test", "object": "chat.completion", "created": 0, "model": "test-vision",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "recognized text"}, "finish_reason": reason}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        })
    }

    async fn mock_api(
        status: &'static str,
        body: Value,
    ) -> (String, tokio::task::JoinHandle<Value>) {
        let body = body.to_string();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let (header_end, content_length) = loop {
                let mut buffer = [0; 4096];
                let count = stream.read(&mut buffer).await.unwrap();
                assert!(count > 0, "Client closed before sending request headers");
                request.extend_from_slice(&buffer[..count]);
                if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]);
                    assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1"));
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    break (end + 4, length);
                }
            };
            while request.len() < header_end + content_length {
                let mut buffer = [0; 4096];
                let count = stream.read(&mut buffer).await.unwrap();
                assert!(count > 0, "Client closed before sending request body");
                request.extend_from_slice(&buffer[..count]);
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            serde_json::from_slice(&request[header_end..header_end + content_length]).unwrap()
        });
        (url, server)
    }

    #[tokio::test]
    async fn sends_png_with_the_requested_extraction_format_and_returns_text() {
        for (preset, format) in [
            (Preset::Text, "plain text"),
            (Preset::Markdown, "preserving headings"),
            (Preset::Code, "indentation"),
            (Preset::Table, "Markdown table"),
        ] {
            let (url, server) = mock_api("200 OK", completion("stop")).await;
            let text = perform_ocr(&url, "test-vision", b"png", Duration::from_secs(5), preset)
                .await
                .unwrap();
            assert_eq!(text, "recognized text");
            let request = server.await.unwrap();
            assert_eq!(request["model"], "test-vision");
            assert_eq!(request["temperature"], TEMPERATURE);
            let prompt = request["messages"][0]["content"][0]["text"]
                .as_str()
                .unwrap();
            assert!(
                prompt.contains(format) && prompt.contains("not translate"),
                "{preset:?}: {prompt}"
            );
            assert_eq!(
                request["messages"][1]["content"][0]["image_url"]["url"],
                "data:image/png;base64,cG5n"
            );
        }
    }

    async fn failure(status: &'static str, body: Value) -> String {
        let (url, server) = mock_api(status, body).await;
        let error = perform_ocr(
            &url,
            "test-vision",
            b"png",
            Duration::from_secs(5),
            Preset::Text,
        )
        .await
        .unwrap_err();
        server.await.unwrap();
        format!("{error:#}")
    }

    #[tokio::test]
    async fn rejects_explicit_refusals_even_with_stop_and_partial_text() {
        for message in [
            json!({"role":"assistant", "content":null, "refusal":"private refusal"}),
            json!({"role":"assistant", "content":"partial", "refusal":"private refusal"}),
            json!({"role":"assistant", "content":[
                {"type":"text", "text":"partial"},
                {"type":"refusal", "refusal":"private refusal"}
            ]}),
            json!({"role":"assistant", "content":{"type":"refusal", "refusal":"private refusal"}}),
        ] {
            let mut reply = completion("stop");
            reply["choices"][0]["message"] = message;
            let error = failure("200 OK", reply).await;
            assert!(error.contains("refused"), "{error}");
            assert!(!error.contains("private refusal"));
        }
    }

    #[tokio::test]
    async fn accepts_primary_text_with_null_refusal_and_ignores_other_choices() {
        let mut reply = completion("stop");
        reply["choices"] = json!([
            {"index":1, "finish_reason":"stop", "message":{"role":"assistant", "refusal":"other"}},
            {"index":0, "finish_reason":"stop", "message":{"role":"assistant", "content":"I cannot comply.", "refusal":null}}
        ]);
        let (url, server) = mock_api("200 OK", reply).await;
        let text = perform_ocr(
            &url,
            "test-vision",
            b"png",
            Duration::from_secs(5),
            Preset::Text,
        )
        .await
        .unwrap();
        server.await.unwrap();
        assert_eq!(text, "I cannot comply.");
    }

    #[tokio::test]
    async fn refuses_incomplete_replies_even_with_text() {
        for (reason, expect) in [
            ("length", "limit"),
            ("content_filter", "filter"),
            ("unrecognized", "incomplete"),
        ] {
            let message = failure("200 OK", completion(reason)).await;
            assert!(message.contains(expect), "{reason}: {message}");
            assert!(!message.contains("recognized text"));
        }
    }

    #[tokio::test]
    async fn missing_finish_reason_is_not_a_complete_reply() {
        let mut reply = completion("stop");
        reply["choices"][0]["finish_reason"] = Value::Null;
        let message = failure("200 OK", reply).await;
        assert!(message.contains("incomplete"), "{message}");
    }

    #[tokio::test]
    async fn reports_http_status_without_echoing_server_data() {
        for (status, expect) in [
            ("503 Service Unavailable", "retry"),
            ("404 Not Found", "--model"),
        ] {
            let message = failure(
                status,
                json!({"error":{"message":"private text","type":"server_error"}}),
            )
            .await;
            assert!(
                message.contains(&status[..3]) && message.contains(expect),
                "{message}"
            );
            assert!(!message.contains("private text"));
        }
    }

    #[tokio::test]
    async fn model_error_in_a_successful_http_response_is_not_a_status_error() {
        let message = failure(
            "200 OK",
            json!({"error":{"message":"private text","type":"invalid_request_error"}}),
        )
        .await;
        assert!(message.contains("--model"), "{message}");
        assert!(
            !message.contains("200 OK") && !message.contains("private text"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn connection_errors_suggest_checking_the_url() {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let url = format!("http://{}/v1", socket.local_addr().unwrap());
        let error = perform_ocr(
            &url,
            "test-vision",
            b"png",
            Duration::from_secs(5),
            Preset::Text,
        )
        .await
        .unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("connect") && message.contains("--url"),
            "{message}"
        );
        assert!(!message.contains(&url));
    }

    #[tokio::test]
    async fn stalled_server_hits_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });
        let error = perform_ocr(
            &url,
            "test-vision",
            b"png",
            Duration::from_millis(50),
            Preset::Text,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("OCR request timed out"));
        assert!(error.to_string().contains("--timeout"));
        server.abort();
    }
}
