use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};

use crate::pairing::PairError;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why a request failed. The message is shown on the phone or the command line.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("request not allowed")]
    NotAllowed,
    #[error("this phone isn't paired")]
    NotPaired,
    #[error("the TV session is still starting")]
    Starting,
    #[error("no tile named {0}")]
    NoTile(String),
    #[error("Enter a name of up to 40 characters.")]
    InvalidName,
    #[error(transparent)]
    Pairing(#[from] PairError),
    #[error("{0:#}")]
    Tv(#[from] anyhow::Error),
    #[error("Iris couldn't show this page. See the terminal for details.")]
    Template(#[from] askama::Error),
    #[error("Iris stopped working on this. See the terminal for details.")]
    Task(#[from] tokio::task::JoinError),
}

impl Error {
    fn status(&self) -> StatusCode {
        match self {
            Self::NotAllowed | Self::Pairing(PairError::WrongCode) => StatusCode::FORBIDDEN,
            Self::NotPaired => StatusCode::UNAUTHORIZED,
            Self::Starting => StatusCode::SERVICE_UNAVAILABLE,
            Self::NoTile(_) => StatusCode::NOT_FOUND,
            Self::InvalidName => StatusCode::BAD_REQUEST,
            Self::Pairing(PairError::Locked) => StatusCode::TOO_MANY_REQUESTS,
            Self::Tv(_) => StatusCode::BAD_GATEWAY,
            Self::Pairing(PairError::Storage(_)) | Self::Template(_) | Self::Task(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        match &self {
            Self::Pairing(PairError::Storage(error)) => {
                eprintln!("could not pair a phone: {error:#}");
            }
            Self::Template(error) => eprintln!("could not render a page: {error}"),
            Self::Task(error) => eprintln!("a request failed: {error}"),
            _ => {}
        }
        (self.status(), self.to_string()).into_response()
    }
}
