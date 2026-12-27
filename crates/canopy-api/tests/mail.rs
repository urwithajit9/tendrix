//! CLD-010: the two links, through a real SMTP conversation.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use tendrix_canopy_api::mail::{self, Mailer, SmtpMailer};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

const FROM: &str = "Tendrix <hello@example.com>";

/// Takes one mail, `slow` before it says anything, and gives back all that
/// the client said.
async fn smtp_server(slow: Duration) -> (String, oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("smtp://{}", listener.local_addr().unwrap());
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let (read, mut write) = socket.into_split();
        let mut lines = BufReader::new(read).lines();
        tokio::time::sleep(slow).await;
        write.write_all(b"220 test\r\n").await.unwrap();
        let (mut heard, mut in_body) = (String::new(), false);
        while let Ok(Some(line)) = lines.next_line().await {
            heard.push_str(&line);
            heard.push('\n');
            let answer: &[u8] = match line.as_str() {
                "." if in_body => {
                    write.write_all(b"250 taken\r\n").await.unwrap();
                    break;
                }
                _ if in_body => continue,
                "DATA" => {
                    in_body = true;
                    b"354 go on\r\n"
                }
                _ => b"250 ok\r\n",
            };
            write.write_all(answer).await.unwrap();
        }
        let _ = tx.send(heard);
    });
    (url, rx)
}

#[tokio::test]
async fn a_reset_link_arrives_whole_and_the_caller_does_not_wait() {
    let (url, heard) = smtp_server(Duration::from_millis(300)).await;
    let mailer = SmtpMailer::new(&url, FROM).unwrap();
    // As long as a real one, so that a line wrapped in transit is noticed.
    let token = "k".repeat(64);
    let mut message = mail::password_reset("https://api.example.com", &token);
    message.to = "ada@example.com".to_owned();

    let asked = std::time::Instant::now();
    mailer.send(message).unwrap();
    assert!(asked.elapsed() < Duration::from_millis(100));

    let heard = tokio::time::timeout(Duration::from_secs(5), heard)
        .await
        .expect("a mail in time")
        .unwrap();
    assert!(heard.contains("MAIL FROM:<hello@example.com>"), "{heard}");
    assert!(heard.contains("RCPT TO:<ada@example.com>"), "{heard}");
    // Quoted-printable breaks a long line with a "=" that the reader removes.
    let text = heard.replace("=\n", "").replace("=3D", "=");
    assert!(
        text.contains(&format!(
            "https://api.example.com/v1/auth/password-reset/confirm?token={token}"
        )),
        "{heard}"
    );
}

#[tokio::test]
async fn a_password_is_never_sent_or_shown_in_the_clear() {
    let secret = "hunter2";
    for url in [
        format!("smtp://me:{secret}@mail.example.com"),
        format!("smtp://me:{secret}@mail.example.com?tls=opportunistic"),
        format!("me:{secret}@mail.example.com"),
        format!("http://me:{secret}@mail.example.com?tls=required"),
    ] {
        let refused = SmtpMailer::new(&url, FROM).unwrap_err().to_string();
        assert!(!refused.contains(secret), "{refused}");
    }
    for url in [
        format!("smtps://me:{secret}@mail.example.com"),
        format!("smtp://me:{secret}@mail.example.com:587?tls=required"),
    ] {
        let mailer = SmtpMailer::new(&url, FROM).unwrap();
        assert!(!format!("{mailer:?}").contains(secret), "Debug shows it");
    }
}

#[tokio::test]
async fn a_sender_that_is_no_address_is_refused_at_startup() {
    assert!(SmtpMailer::new("smtps://mail.example.com", "nobody").is_err());
}
