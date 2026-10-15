//! Sending the two links (CLD-010).
//!
//! A trait with two implementations. [`LogMailer`] writes the message to the
//! log, which is what a laptop wants and what `make canopy-dev` gets;
//! anything else needs an SMTP server, and P3-T12 is where a deployment
//! acquires one.
//!
//! The link itself is never logged in full by the SMTP path and *is* by the
//! log path, which is the point of the log path — but it means `LogMailer`
//! must never be the one a VPS uses by accident. `ApiConfig` chooses by
//! whether `CANOPY_SMTP_URL` is set, and `canopy-api` says which it picked
//! at startup so an operator can see it in the first ten lines of the log.

use std::fmt;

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
