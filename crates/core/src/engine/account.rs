//! Which account an agent works in (`sessions.account`, `accounts.preview`). Core keeps the
//! named fields that the questions give, and nothing else of what the programs said.

use super::own_file;
use super::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use switchyard_proto::{Account, AccountsPreview, AwsState, SessionAccount, LOCAL_HOST};
use switchyard_runner::ask::{Ask, AskEnv, Question};

/// How long what was read of the files stays good.
const FRESH: Duration = Duration::from_secs(60);

/// How long an answer about an account may take.
const ANSWER_LIMIT: Duration = Duration::from_millis(11_500);

fn place(host: &str) -> &str {
    match host {
        LOCAL_HOST => "This computer",
        host => host,
    }
}

/// An account of which nothing is known.
fn empty_account(host: &str) -> Account {
    Account {
        read_at: Utc::now(),
        aws: None,
        kube: None,
        github: None,
        git: None,
        docker_context: None,
        computer: match host {
            LOCAL_HOST => "this computer".to_string(),
            host => host.to_string(),
        },
        notes: Vec::new(),
    }
}

#[derive(Default)]
pub(crate) struct Accounts(Mutex<HashMap<String, Kept>>);

#[derive(Clone, Default)]
struct Kept {
    account: Option<Account>,
    /// Said with the next answer, once: the file that was kept could not be read.
    note: Option<String>,
    /// When the files were last read, not only AWS asked.
    read: Option<Instant>,
}

impl Accounts {
    pub(super) fn forget(&self, session_id: &str) {
        self.lock().remove(session_id);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Kept>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What an earlier question to AWS said stays, for as long as the profile is the same.
fn keep_answer(new: &mut Account, old: Option<&Account>) {
    let (Some(new), Some(old)) = (&mut new.aws, old.and_then(|o| o.aws.as_ref())) else {
        return;
    };
    if new.state == AwsState::NotAsked && new.profile == old.profile {
        new.state = old.state;
        new.account = old.account.clone();
        new.principal = old.principal.clone();
        new.asked_at = old.asked_at;
    }
}

impl Engine {
    fn account_file(&self, id: &str) -> PathBuf {
        self.cfg
            .data_dir
            .join("sessions")
            .join(id)
            .join("account.json")
    }

    fn kept_account(&self, id: &str) -> Kept {
        self.accounts
            .lock()
            .entry(id.to_string())
            .or_insert_with(|| {
                let (account, problem) = own_file::read_or_say(&self.account_file(id));
                Kept {
                    account,
                    note: problem.map(|_| {
                        "What was kept of the account could not be read and was set aside.".into()
                    }),
                    read: None,
                }
            })
            .clone()
    }

    /// `Session.account`.
    pub(crate) fn account_shown(&self, id: &str) -> Option<Account> {
        self.kept_account(id).account
    }

    /// The one question to AWS when an agent starts or is continued.
    pub(super) fn account_at_start(&self, session_id: &str) {
        if !self.settings().ask_aws_identity {
            return;
        }
        let (engine, id) = (self.arc(), session_id.to_string());
        tokio::spawn(async move {
            if let Err(e) = engine.read_account(&id, false, true).await {
                tracing::warn!("the account of {id} is not known: {}", e.message);
            }
        });
    }

    /// Ends within [`ANSWER_LIMIT`]: a read that takes longer goes on and is kept for later.
    pub(crate) async fn sessions_account(&self, p: SessionAccount) -> ApiResult {
        let kept = self.kept_account(&p.id);
        let fresh = kept.read.is_some_and(|at| at.elapsed() < FRESH);
        let mut answer = match kept.account {
            Some(account) if fresh && !p.refresh && !p.ask_aws => account,
            _ => {
                let host = self.session(&p.id)?.host;
                let (engine, id) = (self.arc(), p.id.clone());
                let read =
                    tokio::spawn(async move { engine.read_account(&id, true, p.ask_aws).await });
                match tokio::time::timeout(ANSWER_LIMIT, read).await {
                    Ok(read) => match read.map_err(internal)? {
                        Ok(account) => account,
                        Err(e) if e.code == error_code::CONNECTOR_UNREACHABLE => {
                            self.last_account(&p.id, &host, "is not connected")
                        }
                        Err(e) => return Err(e),
                    },
                    Err(_) => self.last_account(&p.id, &host, "did not answer in time"),
                }
            }
        };
        let note = self
            .accounts
            .lock()
            .get_mut(&p.id)
            .and_then(|k| k.note.take());
        answer.notes.extend(note);
        to_value(&answer)
    }

    /// What was last read, with its time, and why it is not newer.
    fn last_account(&self, id: &str, host: &str, why: &str) -> Account {
        let mut account = self
            .kept_account(id)
            .account
            .unwrap_or_else(|| empty_account(host));
        account.notes.push(format!(
            "{} {why}; this is what was last read.",
            place(host)
        ));
        account
    }

    async fn read_account(&self, id: &str, local: bool, sts: bool) -> Result<Account, RpcError> {
        let session = self.session(id)?;
        let ws = self.workspace(&session.host)?;
        let env = self
            .agent_environment(&session, &ws)
            .await
            .map_err(internal)?;
        let ask = Ask {
            cwd: session.path.clone(),
            question: Question::Account {
                local,
                sts,
                roles: env.roles.clone(),
            },
            env: env.env,
        };
        let mut account = self
            .ask_account(&ws, &session.host, ask, &env.roles)
            .await?;
        if env.now {
            account.notes.push(
                "Switchyard was restarted: this is what a start would get now. Stored \
                 credentials are not read again for a look."
                    .into(),
            );
        }
        let kept = self.kept_account(id);
        keep_answer(&mut account, kept.account.as_ref());
        // The question at the start reads AWS alone: what was read of the rest stays.
        if let (false, Some(old)) = (local, &kept.account) {
            account.kube = old.kube.clone();
            account.github = old.github.clone();
            account.git = old.git.clone();
            account.docker_context = old.docker_context.clone();
        }
        // Nothing learned at a start of an agent without AWS.
        if !local && account.aws.is_none() {
            return Ok(account);
        }
        let note = self.accounts.lock().get(id).and_then(|k| k.note.clone());
        // An agent that was removed meanwhile has no folder of its own any more.
        if self.session(id).is_ok() {
            self.accounts.lock().insert(
                id.to_string(),
                Kept {
                    account: Some(account.clone()),
                    note,
                    read: local.then(Instant::now).or(kept.read),
                },
            );
            let file = self.account_file(id);
            let written = serde_json::to_vec(&account)
                .map_err(std::io::Error::from)
                .and_then(|text| {
                    std::fs::create_dir_all(file.parent().unwrap_or(&self.cfg.data_dir))?;
                    own_file::write(&file, &text)
                });
            if let Err(e) = written {
                tracing::warn!("the account of {id} is not kept: {e}");
            }
            let changed = kept.account.as_ref().is_none_or(|old| {
                let mut old = old.clone();
                old.read_at = account.read_at;
                old != account
            });
            if changed {
                self.emit_session(&self.session(id)?);
            }
        }
        Ok(account)
    }

    async fn ask_account(
        &self,
        ws: &Workspace,
        host: &str,
        ask: Ask,
        roles: &[String],
    ) -> Result<Account, RpcError> {
        let answer = ws
            .ask(ask)
            .await
            .map_err(|e| rpc(error_code::CONNECTOR_UNREACHABLE, e.0))?;
        let Some(answer) = answer else {
            let mut account = empty_account(host);
            account.notes = vec![format!("Update Switchyard on {host} to see its accounts.")];
            return Ok(account);
        };
        let mut account: Account = serde_json::from_value(answer).map_err(internal)?;
        account.computer = empty_account(host).computer;
        if let Some(aws) = &mut account.aws {
            aws.source = Some(match &aws.profile {
                Some(profile) if roles.contains(profile) => {
                    format!("Switchyard credential {profile}")
                }
                _ => "your own login".into(),
            });
        }
        if let Some(github) = &mut account.github {
            github.source = self
                .git_credential_hosts()
                .contains(&github.host)
                .then(|| format!("Switchyard credential git:{}", github.host));
        }
        Ok(account)
    }

    /// What an agent for this repository on this computer would work as, before it is started.
    pub(crate) async fn accounts_preview(&self, p: AccountsPreview) -> ApiResult {
        let host = p.host.clone().unwrap_or_else(|| LOCAL_HOST.into());
        match tokio::time::timeout(ANSWER_LIMIT, self.preview(&host, p)).await {
            Ok(Err(e)) if e.code != error_code::CONNECTOR_UNREACHABLE => Err(e),
            Ok(Ok(account)) => to_value(&account),
            other => {
                let why = match other {
                    Ok(_) => "is not connected",
                    Err(_) => "did not answer in time",
                };
                let mut account = empty_account(&host);
                account.notes = vec![format!("{} {why}.", place(&host))];
                to_value(&account)
            }
        }
    }

    async fn preview(&self, host: &str, p: AccountsPreview) -> Result<Account, RpcError> {
        let ws = self.workspace(host)?;
        let cwd = match p.repo.filter(|r| !r.is_empty()) {
            Some(repo) => repo,
            None if host == LOCAL_HOST => self.cfg.home.to_string_lossy().into_owned(),
            None => ws
                .home()
                .await
                .map_err(|e| rpc(error_code::CONNECTOR_UNREACHABLE, e.0))?,
        };
        let ask = Ask {
            cwd,
            env: AskEnv {
                whole: None,
                added: BTreeMap::new(),
                program: None,
            },
            question: Question::Account {
                local: true,
                sts: p.ask_aws,
                roles: Vec::new(),
            },
        };
        self.ask_account(&ws, host, ask, &[]).await
    }
}
