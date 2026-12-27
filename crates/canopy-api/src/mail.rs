//! Sending the two links (CLD-010).
//!
//! [`SmtpMailer`] hands the message to the server in `CANOPY_SMTP_URL`.
//! [`LogMailer`] writes it to the log, which is what a laptop wants and what
//! `make canopy-dev` gets.
//!
//! The link is never logged by the SMTP path and *is* by the log path, which
//! is the point of the log path, but it means `LogMailer` must never be the
//! one a VPS uses by accident. `canopy-api` says which it picked at startup,
//! so an operator can see it in the first ten lines of the log.

use std::fmt;

use lettre::message::Mailbox;
use lettre::transport::smtp::AsyncSmtpTransport;
use lettre::{AsyncTransport, Tokio1Executor};

/// One message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub to: String,
    pub subject: String,
    pub body: String,
}

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("the message could not be sent: {0}")]
    Send(String),
    #[error("{0}")]
    Config(String),
}

pub trait Mailer: Send + Sync + fmt::Debug {
    /// # Errors
    /// If the message could not be handed over for delivery.
    fn send(&self, message: Message) -> Result<(), MailError>;
}

/// Development: write it where the developer can see it.
#[derive(Debug, Default)]
pub struct LogMailer;

impl Mailer for LogMailer {
    fn send(&self, message: Message) -> Result<(), MailError> {
        tracing::info!(
            to = %message.to,
            subject = %message.subject,
            "no SMTP server configured, so here is the mail:\n{}",
            message.body
        );
        Ok(())
    }
}

/// Production: an SMTP server, over TLS.
#[derive(Debug)]
pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpMailer {
    /// `url` is `smtps://user:password@host` (port 465) or
    /// `smtp://user:password@host?tls=required` (STARTTLS, port 587).
    ///
    /// # Errors
    /// If the URL or `from` cannot be read, or the URL would send the
    /// password and the links unencrypted to another machine. No error
    /// carries the URL, because it holds the password.
    pub fn new(url: &str, from: &str) -> Result<Self, MailError> {
        let bad = |why: &str| MailError::Config(why.to_owned());
        let parsed = url::Url::parse(url).map_err(|_| {
            bad("CANOPY_SMTP_URL is not a URL; \
                 percent-encode special characters in the password")
        })?;
        let encrypted = parsed.scheme() == "smtps"
            || parsed
                .query_pairs()
                .any(|(k, v)| k == "tls" && v == "required");
        let here = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !encrypted && !here {
            return Err(bad(
                "CANOPY_SMTP_URL must use smtps:// or end in ?tls=required",
            ));
        }
        Ok(Self {
            transport: AsyncSmtpTransport::<Tokio1Executor>::from_url(url)
                .map_err(|_| bad("CANOPY_SMTP_URL is not a usable SMTP address"))?
                .build(),
            from: from
                .parse()
                .map_err(|_| bad("CANOPY_MAIL_FROM is not an email address"))?,
        })
    }
}

impl Mailer for SmtpMailer {
    /// Returns before the mail has gone. Waiting would make the answer to a
    /// known address slower than to an unknown one, which tells a stranger
    /// who has an account.
    ///
    /// shortcut: tried once, and lost if the service stops at that moment.
    /// The person asks for a new link; a stored queue if that ever matters.
    fn send(&self, message: Message) -> Result<(), MailError> {
        let to: Mailbox = message
            .to
            .parse()
            .map_err(|_| MailError::Send("not an address".to_owned()))?;
        let mail = lettre::Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(message.subject)
            .body(message.body)
            .map_err(|e| MailError::Send(e.to_string()))?;
        let transport = self.transport.clone();
        tokio::spawn(async move {
            match transport.send(mail).await {
                Ok(_) => tracing::info!("a mail was handed to the SMTP server"),
                Err(e) => tracing::error!(error = %e, "a mail could not be sent"),
            }
        });
        Ok(())
    }
}

/// A mailer that keeps what it was given. For tests, so that the contents
/// of a verification mail can be asserted on rather than assumed.
#[derive(Debug, Default)]
pub struct RecordingMailer {
    sent: std::sync::Mutex<Vec<Message>>,
}

impl RecordingMailer {
    #[must_use]
    pub fn sent(&self) -> Vec<Message> {
        match self.sent.lock() {
            Ok(s) => s.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
}

impl Mailer for RecordingMailer {
    fn send(&self, message: Message) -> Result<(), MailError> {
        match self.sent.lock() {
            Ok(mut s) => s.push(message),
            Err(poisoned) => poisoned.into_inner().push(message),
        }
        Ok(())
    }
}

/// The body of a verification mail.
#[must_use]
pub fn verification(public_url: &str, token: &str) -> Message {
    Message {
        to: String::new(),
        subject: "Confirm your Tendrix address".to_owned(),
        body: format!(
            "Confirm this address to finish setting up your Tendrix account:\n\n\
             {public_url}/v1/auth/verify?token={token}\n\n\
             The link works once and expires in 24 hours. If you did not ask \
             for an account, nothing has been created that you need to undo — \
             ignore this message.\n"
        ),
    }
}

/// The body of a password reset mail.
#[must_use]
pub fn password_reset(public_url: &str, token: &str) -> Message {
    Message {
        to: String::new(),
        subject: "Reset your Tendrix password".to_owned(),
        body: format!(
            "Somebody asked to reset the password on this Tendrix account:\n\n\
             {public_url}/v1/auth/password-reset/confirm?token={token}\n\n\
             The link works once and expires in one hour. If it was not you, \
             your password has not changed and you do not need to do \
             anything.\n"
        ),
    }
}
