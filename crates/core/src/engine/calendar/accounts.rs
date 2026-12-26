//! The owner's OAuth client, the accounts and their tokens. Nothing is kept yet.

use super::*;
use serde::{Deserialize, Serialize};
use std::path::Path;
use switchyard_proto::{CalendarAccounts, RemoveAccountParams, SetClientParams};
use switchyard_secrets::Secret;

/// The file in the data folder. No secret is in it.
const FILE: &str = "calendar.json";

#[derive(Default)]
pub(crate) struct Kept {}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct CalendarFile {
    pub(crate) client_id: String,
    #[serde(default)]
    pub(crate) accounts: Vec<StoredAccount>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct StoredAccount {
    pub(crate) account: String,
    /// When the owner signed in.
    pub(crate) since: DateTime<Utc>,
}

impl CalendarFile {
    /// Empty when there is none or it cannot be read.
    pub(crate) fn load(data_dir: &Path) -> Self {
        std::fs::read(data_dir.join(FILE))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }
}

impl Engine {
    /// Whether an account is signed in, for a hold that waits for the calendar after a start.
    // Used by Task 5, which removes this.
    #[allow(dead_code)]
    pub(crate) fn calendar_has_accounts(&self) -> bool {
        !CalendarFile::load(&self.cfg.data_dir).accounts.is_empty()
    }

    pub(crate) async fn calendar_set_client(&self, _params: SetClientParams) -> ApiResult {
        Err(conflict("A Google client cannot be saved yet."))
    }

    pub(crate) async fn calendar_accounts(&self) -> ApiResult {
        self.calendar_card_opened();
        to_value(&CalendarAccounts::default())
    }

    pub(crate) async fn calendar_remove_account(&self, _params: RemoveAccountParams) -> ApiResult {
        Err(not_found("account"))
    }

    /// The access token in memory, or a new one for the stored refresh token.
    pub async fn calendar_access_token(&self, _account: &str) -> Result<Secret, CalendarError> {
        Err(CalendarError::NoClient)
    }

    /// A new account, or a new refresh token for one that is there.
    pub async fn calendar_add_account(
        &self,
        _account: &str,
        _refresh: Secret,
    ) -> Result<(), CalendarError> {
        Err(CalendarError::NoClient)
    }

    /// Marks the account refused and tells the owner once.
    pub async fn calendar_login_ended(&self, _account: &str, _why: LoginEnd) {}
}
