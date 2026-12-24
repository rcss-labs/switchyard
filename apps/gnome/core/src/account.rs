//! The words of the account an agent works in, with the owner's names and colours.

use crate::copies::visible;
use switchyard_proto::*;

/// One small mark at the top of an agent's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub words: String,
    pub colour: Option<ProjectColor>,
}

fn named<'a>(
    settings: Option<&'a Settings>,
    kind: MarkKind,
    value: &str,
) -> Option<&'a AccountMark> {
    settings?
        .account_marks
        .iter()
        .find(|m| m.kind == kind && m.value == value)
}

fn mark(settings: Option<&Settings>, kind: MarkKind, word: &str, value: &str) -> Mark {
    let owners = named(settings, kind, value);
    let shown = owners.map_or(value, |m| &m.name);
    Mark {
        words: format!("{word} {}", visible(shown)),
        colour: owners.map(|m| m.colour),
    }
}

pub fn marks(account: &Account, settings: Option<&Settings>) -> Vec<Mark> {
    let mut marks = vec![];
    if let Some(aws) = &account.aws {
        match (&aws.account, &aws.profile) {
            (Some(id), _) => marks.push(mark(settings, MarkKind::AwsAccount, "AWS", id)),
            (None, Some(profile)) => marks.push(Mark {
                words: format!("AWS profile {}", visible(profile)),
                colour: None,
            }),
            (None, None) => marks.push(Mark {
                words: "AWS: account not known".into(),
                colour: None,
            }),
        }
    }
    if let Some(kube) = &account.kube {
        marks.push(mark(
            settings,
            MarkKind::KubeContext,
            "Kubernetes",
            &kube.context,
        ));
    }
    if let Some(github) = &account.github {
        marks.push(mark(
            settings,
            MarkKind::GithubLogin,
            "GitHub",
            &github.login,
        ));
    }
    marks
}

/// The marks as one line, for the tooltip of a row.
pub fn line(account: &Account, settings: Option<&Settings>) -> Option<String> {
    let words: Vec<String> = marks(account, settings)
        .into_iter()
        .map(|m| m.words)
        .collect();
    (!words.is_empty()).then(|| words.join(" \u{b7} "))
}

fn from(source: Option<&str>) -> Option<String> {
    source.map(|s| format!("from {}", visible(s)))
}

fn aws_state(aws: &AwsAccount) -> Option<String> {
    let login = match &aws.profile {
        Some(profile) => format!("aws sso login --profile {}", visible(profile)),
        None => "aws sso login".into(),
    };
    Some(match aws.state {
        AwsState::Known => return None,
        AwsState::NotAsked => "account not asked".into(),
        AwsState::Expired => format!("Not known: the login has expired. Run `{login}`."),
        AwsState::NoCredentials => "Not known: there are no credentials.".into(),
        AwsState::NoAnswer => "Not known: AWS did not answer.".into(),
        AwsState::NoTool => "Not known: the `aws` program is not there.".into(),
    })
}

/// The card: a heading, its words, and the owner's colour. A part the agent has nothing for is left
/// out.
pub fn lines(
    account: &Account,
    settings: Option<&Settings>,
) -> Vec<(&'static str, String, Option<ProjectColor>)> {
    let mut lines = vec![];
    let join = |parts: Vec<Option<String>>| {
        parts
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" \u{b7} ")
    };
    let owners = |kind, value: &str| {
        let owners = named(settings, kind, value);
        let value = visible(value);
        match owners {
            Some(mark) => (
                format!("{value} ({})", visible(&mark.name)),
                Some(mark.colour),
            ),
            None => (value, None),
        }
    };
    if let Some(aws) = &account.aws {
        let (id, colour) = match &aws.account {
            Some(id) => {
                let (words, colour) = owners(MarkKind::AwsAccount, id);
                (Some(words), colour)
            }
            None => (None, None),
        };
        let words = join(vec![
            aws_state(aws),
            id,
            aws.principal.as_deref().map(visible),
            aws.region.as_deref().map(visible),
            aws.profile
                .as_ref()
                .map(|p| format!("profile {}", visible(p))),
            from(aws.source.as_deref()),
            aws.asked_at.map(|at| {
                let at = at.with_timezone(&chrono::Local);
                format!("asked at {}", at.format("%H:%M"))
            }),
        ]);
        lines.push(("AWS", words, colour));
    }
    if let Some(kube) = &account.kube {
        let (context, colour) = owners(MarkKind::KubeContext, &kube.context);
        let words = join(vec![
            Some(format!("context {context}")),
            kube.cluster
                .as_ref()
                .map(|c| format!("cluster {}", visible(c))),
            kube.namespace
                .as_ref()
                .map(|n| format!("namespace {}", visible(n))),
        ]);
        lines.push(("Kubernetes", words, colour));
    }
    if let Some(github) = &account.github {
        let (login, colour) = owners(MarkKind::GithubLogin, &github.login);
        let words = join(vec![
            Some(login),
            Some(visible(&github.host)),
            from(github.source.as_deref()),
        ]);
        lines.push(("GitHub", words, colour));
    }
    if let Some(git) = &account.git {
        let words = join(vec![
            git.name.as_deref().map(visible),
            git.email.as_deref().map(visible),
        ]);
        lines.push(("Git", words, None));
    }
    if let Some(docker) = &account.docker_context {
        lines.push(("Docker", format!("context {}", visible(docker)), None));
    }
    lines.push(("Computer", visible(&account.computer), None));
    lines
}
