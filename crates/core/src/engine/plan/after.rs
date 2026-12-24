//! What became of an agent's work after its merge: the tags of its repository, read with git, and
//! the releases that GitHub lists. Only reads.

use super::*;
use serde::{Deserialize, Serialize};

/// Tags and releases are asked about this often while somebody looks.
const EVERY: chrono::TimeDelta = chrono::TimeDelta::seconds(60);

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct After {
    /// The merged commit that was asked about.
    pub commit: Option<String>,
    /// The tags that hold it, the oldest first.
    pub holding: Vec<String>,
    /// Those of the stated tags that there are.
    pub present: Vec<String>,
    /// Those of a holding tag or of a stated name.
    pub releases: Vec<Release>,
    pub problem: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Release {
    pub tag: String,
    pub name: String,
    pub url: String,
}

/// What was last asked about one agent, and when.
pub(super) type Asked = (DateTime<Utc>, Option<String>, Vec<String>);

/// The tags and releases that the stated steps of an agent name.
fn names(stated: &StatedPlan) -> Vec<String> {
    let goals = stated.groups.iter().flat_map(|g| &g.goals);
    let mut names: Vec<String> = goals
        .flat_map(|g| &g.steps)
        .flat_map(|s| [&s.tag, &s.release])
        .flatten()
        .cloned()
        .collect();
    names.sort();
    names.dedup();
    names
}

impl Engine {
    /// The `owner/name` on GitHub of the agent's repository, as a pull request of it names it.
    fn plan_slug(&self, session: &Session, sessions: &[Session]) -> Option<String> {
        let same = sessions
            .iter()
            .filter(|s| s.host == session.host && s.repo_path == session.repo_path);
        std::iter::once(session)
            .chain(same)
            .find_map(|s| Some(self.pull_known(&s.id)?.repo))
    }

    pub(super) async fn plan_after(&self) {
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        for session in &sessions {
            let Some(repo) = session.repo_path.as_deref() else {
                continue;
            };
            let commit = self.pulls.merged_commit(&session.id);
            let names = {
                let kept = self.plan.kept.lock().unwrap();
                kept.stated.get(&session.id).map(|s| names(&s.plan))
            };
            let names = names.unwrap_or_default();
            if commit.is_none() && names.is_empty() {
                continue;
            }
            if session.host != LOCAL_HOST && self.host_needs_update(&session.host) {
                continue;
            }
            let now = self.now();
            {
                let mut asked = self.plan.asked.lock().unwrap();
                let fresh = asked
                    .get(&session.id)
                    .is_some_and(|(at, c, n)| now - *at < EVERY && *c == commit && *n == names);
                if fresh {
                    continue;
                }
                let new = (now, commit.clone(), names.clone());
                asked.insert(session.id.clone(), new);
            }
            let before = self
                .plan
                .kept
                .lock()
                .unwrap()
                .after
                .get(&session.id)
                .cloned();
            let before = before.unwrap_or_default();
            let slug = self.plan_slug(session, &sessions);
            let after = self
                .plan_read_after(session, repo, slug, commit, names, before)
                .await;
            let changed = {
                let mut kept = self.plan.kept.lock().unwrap();
                let changed = kept.after.get(&session.id) != Some(&after);
                kept.after.insert(session.id.clone(), after);
                changed
            };
            if changed {
                self.plan.touch();
                self.plan_keep();
            }
        }
    }

    async fn plan_read_after(
        &self,
        session: &Session,
        repo: &str,
        slug: Option<String>,
        commit: Option<String>,
        names: Vec<String>,
        before: After,
    ) -> After {
        let mut after = After {
            commit: commit.clone(),
            ..After::default()
        };
        let found = match self.workspace(&session.host) {
            Ok(ws) => ws
                .tags_with(repo, commit.clone(), names.clone())
                .await
                .map_err(|e| e.0),
            Err(e) => Err(e.message),
        };
        match found {
            Ok(found) => {
                after.holding = found.holding;
                after.present = found.present;
            }
            Err(why) => {
                let what = format!(
                    "The tags of {} could not be read: {why}",
                    super::project(session).1
                );
                after.problem = Some(text::cut(&what, stated::NOTE));
                after.holding = before.holding.clone();
                after.present = before.present.clone();
            }
        }
        // Without an answer of GitHub, what it said before stays.
        after.releases = before.releases;
        let (Some(slug), None) = (slug, self.pulls.limit()) else {
            return after;
        };
        let Ok(github) = self.github_pulls().await else {
            return after;
        };
        if let Some(commit) = &commit {
            match github.tags(&slug).await {
                Ok(tags) => {
                    for (tag, sha) in tags {
                        if sha == *commit && !after.holding.contains(&tag) {
                            after.holding.push(tag);
                        }
                    }
                }
                Err(e) => self.pulls.note_limit(&e),
            }
        }
        match github.releases(&slug).await {
            Ok(releases) => {
                let wanted = |name: &String| after.holding.contains(name) || names.contains(name);
                after.releases = releases
                    .into_iter()
                    .filter(|r| wanted(&r.tag) || wanted(&r.name))
                    .map(|r| Release {
                        tag: text::cut(&r.tag, stated::TITLE),
                        name: text::cut(&r.name, stated::TITLE),
                        url: r.url,
                    })
                    .collect();
            }
            Err(e) => self.pulls.note_limit(&e),
        }
        after
    }
}
