//! The Containers part of the Machine page, from `machine.status.docker`: which containers are shown and
//! under which agent, the words for every state of Docker, and what the chosen container says about
//! itself. No GTK and no I/O. Text in a container (names, images, folders) comes from Docker and Compose
//! files, so it is only ever shown as plain text.

use crate::machine::{format_bytes, format_rate};
use crate::usage::NOT_AVAILABLE;
use chrono::{DateTime, Utc};
use switchyard_proto::*;

pub const NOT_FROM_AN_AGENT: &str = "Not from an agent";
pub const NOT_RUNNING: &str = "Docker is not running.";
pub const NO_CONTAINERS: &str = "No containers are running.";
/// Membership in the `docker` group is what decides, and it is a large permission: it gives control over
/// this computer. So the owner is told to look into it, not to add the account at once.
pub const NO_ACCESS: &str = "This account may not use Docker, so the containers cannot be listed. Membership in the docker group decides that, and it gives full control of this computer: look into it before changing it.";

/// What the Machine page shows of Docker.
#[derive(Debug, Clone, PartialEq)]
pub enum DockerView<'a> {
    /// An older Core, no Docker on this computer, or Docker not looked at yet: nothing at all.
    Hidden,
    /// Docker is there but cannot list containers, or there are none: one line in words.
    Notice(&'static str),
    Running(&'a DockerStatus),
}

pub fn docker_view(docker: Option<&DockerStatus>) -> DockerView<'_> {
    match docker {
        None => DockerView::Hidden,
        Some(d) => match d.state {
            DockerState::NotInstalled => DockerView::Hidden,
            // A state this version does not know is treated as not running.
            DockerState::NotRunning | DockerState::Unknown => DockerView::Notice(NOT_RUNNING),
            DockerState::NoAccess => DockerView::Notice(NO_ACCESS),
            DockerState::Running if d.containers.is_empty() => DockerView::Notice(NO_CONTAINERS),
            DockerState::Running => DockerView::Running(d),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    FromAgents,
    Others,
}

impl Filter {
    pub const ALL: [Filter; 3] = [Filter::All, Filter::FromAgents, Filter::Others];
    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::FromAgents => "From agents",
            Filter::Others => "Others",
        }
    }
    fn keeps(self, container: &MachineContainer) -> bool {
        match self {
            Filter::All => true,
            Filter::FromAgents => container.session_id.is_some(),
            Filter::Others => container.session_id.is_none(),
        }
    }
}

/// The containers of one agent, or the ones that belong to none.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// None for "Not from an agent".
    pub session_id: Option<String>,
    pub title: String,
    pub summary: String,
    /// The heaviest on the processor first.
    pub containers: Vec<MachineContainer>,
}

/// The processor and memory of containers together; None when no container has a reading, which is not zero.
fn totals<'a>(
    containers: impl Iterator<Item = &'a MachineContainer> + Clone,
) -> (Option<f64>, Option<u64>) {
    let cpu: Vec<f64> = containers
        .clone()
        .filter_map(|c| c.load.cpu_percent)
        .collect();
    let memory: Vec<u64> = containers.filter_map(|c| c.load.memory_bytes).collect();
    (
        (!cpu.is_empty()).then(|| cpu.iter().sum()),
        (!memory.is_empty()).then(|| memory.iter().sum()),
    )
}

/// "3 containers · 8% · 1.0 GB"; a dash for what no container could be measured for.
pub fn summary(containers: &[&MachineContainer]) -> String {
    let (cpu, memory) = totals(containers.iter().copied());
    format!(
        "{} container{} · {} · {}",
        containers.len(),
        if containers.len() == 1 { "" } else { "s" },
        cpu.map_or("–".to_string(), |v| percent(Some(v))),
        memory.map_or("–".to_string(), |b| format_bytes(b as f64))
    )
}

/// The shown containers under the agent each belongs to, the agents in the order their first container
/// appears, and the ones that belong to none last. `agent_name` gives the name of an agent by its id.
pub fn groups(
    docker: &DockerStatus,
    filter: Filter,
    agent_name: impl Fn(&str) -> Option<String>,
) -> Vec<Group> {
    let shown: Vec<&MachineContainer> = docker
        .containers
        .iter()
        .filter(|c| filter.keeps(c))
        .collect();
    let mut order: Vec<Option<&str>> = vec![];
    for c in &shown {
        let key = c.session_id.as_deref();
        if !order.contains(&key) {
            order.push(key);
        }
    }
    // The ones from no agent come last.
    order.sort_by_key(|key| key.is_none());
    order
        .into_iter()
        .map(|key| {
            let mut items: Vec<&MachineContainer> = shown
                .iter()
                .copied()
                .filter(|c| c.session_id.as_deref() == key)
                .collect();
            items.sort_by(|a, b| {
                b.load
                    .cpu_percent
                    .unwrap_or(0.0)
                    .partial_cmp(&a.load.cpu_percent.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.name.cmp(&b.name))
            });
            Group {
                session_id: key.map(str::to_string),
                title: match key {
                    None => NOT_FROM_AN_AGENT.to_string(),
                    Some(id) => agent_name(id).unwrap_or_else(|| "An agent that is gone".into()),
                },
                summary: summary(&items),
                containers: items.into_iter().cloned().collect(),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerColumn {
    Container,
    State,
    Image,
    Graph,
    Now,
    Memory,
    Ports,
    UpFor,
}

impl ContainerColumn {
    pub const ALL: [ContainerColumn; 8] = [
        ContainerColumn::Container,
        ContainerColumn::State,
        ContainerColumn::Image,
        ContainerColumn::Graph,
        ContainerColumn::Now,
        ContainerColumn::Memory,
        ContainerColumn::Ports,
        ContainerColumn::UpFor,
    ];
    pub fn title(self) -> &'static str {
        match self {
            ContainerColumn::Container => "Container",
            ContainerColumn::State => "State",
            ContainerColumn::Image => "Image",
            ContainerColumn::Graph => "",
            ContainerColumn::Now => "Now",
            ContainerColumn::Memory => "Memory",
            ContainerColumn::Ports => "Ports",
            ContainerColumn::UpFor => "Up for",
        }
    }
    /// Pixels the column needs; the container's name takes what is left.
    pub fn width(self) -> i32 {
        match self {
            ContainerColumn::Container => 150,
            ContainerColumn::State => 96,
            ContainerColumn::Image => 140,
            ContainerColumn::Graph => 84,
            ContainerColumn::Now => 56,
            ContainerColumn::Memory => 78,
            ContainerColumn::Ports => 90,
            ContainerColumn::UpFor => 66,
        }
    }
}

/// The columns of the container list that fit `width` pixels, in their order. The image goes first, then
/// the graph and the ports; the name, state, processor, memory and time up stay.
pub fn container_columns_for_width(width: i32) -> Vec<ContainerColumn> {
    use ContainerColumn::*;
    let mut kept = vec![Container, State, Now, Memory, UpFor];
    let mut used: i32 = kept.iter().map(|c| c.width()).sum();
    for column in [Ports, Graph, Image] {
        if used + column.width() <= width {
            used += column.width();
            kept.push(column);
        }
    }
    ContainerColumn::ALL
        .into_iter()
        .filter(|c| kept.contains(c))
        .collect()
}

/// The containers of one agent, for its row in the table and for "Its containers".
pub fn containers_of<'a>(
    docker: Option<&'a DockerStatus>,
    session_id: &str,
) -> Vec<&'a MachineContainer> {
    docker
        .map(|d| {
            d.containers
                .iter()
                .filter(|c| c.session_id.as_deref() == Some(session_id))
                .collect()
        })
        .unwrap_or_default()
}

/// The chosen container stays chosen while it is listed (a container is told apart by its id, so a new one
/// with the same name is another container), and the choice is gone as soon as it stops.
pub fn keep_selection(docker: Option<&DockerStatus>, chosen: Option<&str>) -> Option<String> {
    let docker = docker?;
    chosen
        .filter(|id| docker.containers.iter().any(|c| c.id == *id))
        .map(str::to_string)
}

/// A share of the whole computer: "4%", "0.4%".
pub fn percent(value: Option<f64>) -> String {
    match value {
        None => NOT_AVAILABLE.into(),
        Some(v) if v > 0.0 && v < 1.0 => format!("{v:.1}%"),
        Some(v) => format!("{}%", v.round() as i64),
    }
}

pub fn memory(container: &MachineContainer) -> String {
    container
        .load
        .memory_bytes
        .map_or_else(|| NOT_AVAILABLE.into(), |b| format_bytes(b as f64))
}

/// The first number of every published port: "8090, 50000"; "–" for a container with none.
pub fn short_ports(container: &MachineContainer) -> String {
    let ports: Vec<&str> = container
        .ports
        .iter()
        .map(|p| p.split(' ').next().unwrap_or(p))
        .collect();
    if ports.is_empty() {
        "–".into()
    } else {
        ports.join(", ")
    }
}

/// "41 min", "6 h", "4 days"
pub fn up_for(started: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let Some(started) = started else {
        return NOT_AVAILABLE.into();
    };
    let minutes = (now - started).num_minutes().max(0);
    match minutes {
        m if m < 60 => format!("{m} min"),
        m if m < 48 * 60 => format!("{} h", m / 60),
        m => format!("{} days", m / 1440),
    }
}

pub fn health_label(health: ContainerHealth) -> &'static str {
    match health {
        ContainerHealth::Healthy => "Healthy",
        ContainerHealth::Starting => "Starting",
        ContainerHealth::Unhealthy => "Unhealthy",
        ContainerHealth::None => "Running",
    }
}

/// Why Switchyard says the container belongs to the agent. `repository` is the repository the agent works
/// in, when it is known.
pub fn why(container: &MachineContainer, repository: Option<&str>) -> String {
    match container.relation {
        ContainerRelation::OwnFolder => "Started from this agent's own folder.".into(),
        ContainerRelation::Repository => match repository {
            Some(repo) => format!("Started from the {repo} repository, where this agent works, but not from its own folder. You may have started it yourself."),
            None => "Started from the repository where this agent works, but not from its own folder. You may have started it yourself.".into(),
        },
        ContainerRelation::None => "No agent's folder or repository is behind it.".into(),
    }
}

/// The figures of the chosen container, as name and value.
pub fn facts(container: &MachineContainer, now: DateTime<Utc>) -> Vec<(&'static str, String)> {
    let load = &container.load;
    let mut facts = vec![
        ("Processor", percent(load.cpu_percent)),
        (
            "Memory",
            match (load.memory_bytes, container.memory_limit_bytes) {
                (None, _) => NOT_AVAILABLE.into(),
                (Some(used), Some(limit)) => {
                    format!(
                        "{} of {}",
                        format_bytes(used as f64),
                        format_bytes(limit as f64)
                    )
                }
                (Some(used), None) => format!("{}, no limit", format_bytes(used as f64)),
            },
        ),
        (
            "Disk",
            load.disk_bytes_per_second
                .map_or_else(|| NOT_AVAILABLE.into(), format_rate),
        ),
        (
            "Network",
            load.network_bytes_per_second
                .map_or_else(|| NOT_AVAILABLE.into(), format_rate),
        ),
        ("Up for", up_for(container.started_at, now)),
    ];
    if container.restarts > 0 {
        facts.push((
            "Restarted",
            match container.restarts {
                1 => "1 time".into(),
                n => format!("{n} times"),
            },
        ));
    }
    facts
}

/// What else is known of the chosen container: a heading and its lines.
pub fn details(container: &MachineContainer) -> Vec<(&'static str, Vec<String>)> {
    let mut details = vec![("Image", vec![container.image.clone()])];
    if let Some(project) = &container.project {
        details.push((
            "Compose project",
            vec![match &container.service {
                Some(service) => format!("{project}, service {service}"),
                None => project.clone(),
            }],
        ));
    }
    details.push((
        "Ports",
        if container.ports.is_empty() {
            vec!["None published".to_string()]
        } else {
            container.ports.clone()
        },
    ));
    if let Some(folder) = &container.folder {
        details.push(("Started from", vec![folder.clone()]));
    }
    if !container.mounts.is_empty() {
        details.push(("Folders it uses", container.mounts.clone()));
    }
    if !container.volumes.is_empty() {
        details.push(("Volumes", container.volumes.clone()));
    }
    details.push(("ID", vec![container.id.clone()]));
    details
}

/// The Docker panel: its engine, and what runs.
pub fn engine_name(docker: &DockerStatus) -> Option<String> {
    match (&docker.name, &docker.version) {
        (Some(name), Some(version)) => Some(format!("{name} {version}")),
        (Some(name), None) => Some(name.clone()),
        (None, Some(version)) => Some(format!("Docker {version}")),
        (None, None) => None,
    }
}

pub fn docker_facts(docker: &DockerStatus) -> Vec<(&'static str, String)> {
    let all: Vec<&MachineContainer> = docker.containers.iter().collect();
    let from_agents = docker
        .containers
        .iter()
        .filter(|c| c.session_id.is_some())
        .count();
    let (cpu, memory) = totals(docker.containers.iter());
    let size =
        |bytes: Option<u64>| bytes.map_or_else(|| NOT_AVAILABLE.into(), |b| format_bytes(b as f64));
    vec![
        (
            "Running",
            format!("{} ({from_agents} from agents)", all.len()),
        ),
        ("Processor", percent(cpu)),
        (
            "Memory",
            memory.map_or_else(|| NOT_AVAILABLE.into(), |b| format_bytes(b as f64)),
        ),
        ("Images on disk", size(docker.images_bytes)),
        ("Volumes on disk", size(docker.volumes_bytes)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_docker;

    fn docker() -> DockerStatus {
        sample_docker(360)
    }

    #[test]
    fn containers_without_any_reading_show_no_figure_instead_of_zero() {
        let mut d = docker();
        for c in &mut d.containers {
            c.load = Default::default();
        }
        let all: Vec<&MachineContainer> = d.containers.iter().collect();
        assert_eq!(summary(&all), "8 containers · – · –");
        let facts = docker_facts(&d);
        assert_eq!(facts[1], ("Processor", NOT_AVAILABLE.to_string()));
        assert_eq!(facts[2], ("Memory", NOT_AVAILABLE.to_string()));
        // One reading is enough to total what there is.
        d.containers[0].load.cpu_percent = Some(2.0);
        let all: Vec<&MachineContainer> = d.containers.iter().collect();
        assert!(summary(&all).contains("2%"));
    }

    fn state(state: DockerState) -> DockerStatus {
        DockerStatus {
            state,
            ..Default::default()
        }
    }

    fn names(id: &str) -> Option<String> {
        match id {
            "ag-flaky" => Some("Fix flaky retry test".into()),
            "ag-docdb" => Some("Move dev Mongo to DocumentDB".into()),
            "ag-certs" => Some("Rotate Jenkins agent certs".into()),
            _ => None,
        }
    }

    #[test]
    fn nothing_is_shown_without_docker_and_every_other_state_has_its_words() {
        assert_eq!(docker_view(None), DockerView::Hidden);
        assert_eq!(
            docker_view(Some(&state(DockerState::NotInstalled))),
            DockerView::Hidden
        );
        assert_eq!(
            docker_view(Some(&state(DockerState::NotRunning))),
            DockerView::Notice("Docker is not running.")
        );
        // A state this version does not know reads as not running.
        assert_eq!(
            docker_view(Some(&state(DockerState::Unknown))),
            DockerView::Notice("Docker is not running.")
        );
        assert_eq!(
            docker_view(Some(&state(DockerState::Running))),
            DockerView::Notice("No containers are running.")
        );
        assert!(matches!(
            docker_view(Some(&docker())),
            DockerView::Running(_)
        ));
    }

    #[test]
    fn without_access_the_owner_is_told_what_decides_it_and_not_to_add_the_account_blindly() {
        let DockerView::Notice(text) = docker_view(Some(&state(DockerState::NoAccess))) else {
            panic!("a notice");
        };
        assert!(text.contains("may not use Docker"));
        assert!(text.contains("docker group"));
        let lower = text.to_lowercase();
        assert!(
            !lower.contains("usermod")
                && !lower.contains("add yourself")
                && !lower.contains("add this account")
        );
    }

    #[test]
    fn containers_sit_under_their_agent_and_the_others_come_last() {
        let docker = docker();
        let groups = groups(&docker, Filter::All, names);
        let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Fix flaky retry test",
                "Move dev Mongo to DocumentDB",
                "Rotate Jenkins agent certs",
                "Not from an agent"
            ]
        );
        assert_eq!(groups[3].session_id, None);
        // The heaviest first inside a group.
        let retry: Vec<&str> = groups[0]
            .containers
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(retry, ["retry-postgres-1", "retry-api-1", "retry-valkey-1"]);
        assert_eq!(groups[0].summary, "3 containers · 8% · 1.0 GB");
        assert_eq!(groups[2].summary, "1 container · 2% · 1.9 GB");
    }

    #[test]
    fn the_filter_keeps_the_containers_from_agents_or_the_others() {
        let docker = docker();
        let count = |f| {
            groups(&docker, f, names)
                .iter()
                .map(|g| g.containers.len())
                .sum::<usize>()
        };
        assert_eq!(
            (
                count(Filter::All),
                count(Filter::FromAgents),
                count(Filter::Others)
            ),
            (8, 6, 2)
        );
        let others = groups(&docker, Filter::Others, names);
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].title, "Not from an agent");
        assert_eq!(
            Filter::ALL.map(Filter::label),
            ["All", "From agents", "Others"]
        );
    }

    #[test]
    fn the_chosen_container_survives_a_refresh_and_is_gone_when_it_stops() {
        let mut docker = docker();
        assert_eq!(
            keep_selection(Some(&docker), Some("a81d55e0c9f2")).as_deref(),
            Some("a81d55e0c9f2")
        );
        // A refresh with other figures keeps it.
        docker.containers[1].load.cpu_percent = Some(9.0);
        assert_eq!(
            keep_selection(Some(&docker), Some("a81d55e0c9f2")).as_deref(),
            Some("a81d55e0c9f2")
        );
        // It stops; one with the same name started by someone else has another id.
        docker.containers[1].id = "ffffffffffff".into();
        assert_eq!(keep_selection(Some(&docker), Some("a81d55e0c9f2")), None);
        // Docker goes away altogether.
        assert_eq!(keep_selection(None, Some("3f9c1a7be204")), None);
        assert_eq!(keep_selection(Some(&docker), None), None);
    }

    #[test]
    fn the_container_says_why_it_belongs_to_the_agent() {
        let docker = docker();
        let own = &docker.containers[0];
        assert_eq!(
            why(own, Some("infra")),
            "Started from this agent's own folder."
        );
        let jenkins = docker
            .containers
            .iter()
            .find(|c| c.relation == ContainerRelation::Repository)
            .unwrap();
        assert_eq!(
            why(jenkins, Some("ci-tools")),
            "Started from the ci-tools repository, where this agent works, but not from its own folder. You may have started it yourself."
        );
        let none = docker
            .containers
            .iter()
            .find(|c| c.relation == ContainerRelation::None)
            .unwrap();
        assert_eq!(
            why(none, None),
            "No agent's folder or repository is behind it."
        );
    }

    #[test]
    fn the_figures_of_a_container_read_plainly() {
        let docker = docker();
        let api = docker
            .containers
            .iter()
            .find(|c| c.name == "retry-api-1")
            .unwrap();
        let now = api.started_at.unwrap() + chrono::Duration::minutes(41);
        let facts = facts(api, now);
        assert_eq!(
            facts,
            [
                ("Processor", "3%".to_string()),
                ("Memory", "380.0 MB of 1.0 GB".to_string()),
                ("Disk", "200.0 KB/s".to_string()),
                ("Network", "400.0 KB/s".to_string()),
                ("Up for", "41 min".to_string()),
                ("Restarted", "3 times".to_string()),
            ]
        );
        let valkey = &docker.containers[2];
        assert_eq!(percent(valkey.load.cpu_percent), "0.4%");
        let grafana = docker
            .containers
            .iter()
            .find(|c| c.name == "monitoring-grafana-1")
            .unwrap();
        assert_eq!(super::facts(grafana, now)[1].1, "210.0 MB, no limit");
        assert_eq!(short_ports(&docker.containers[5]), "8090, 50000");
        assert_eq!(up_for(None, now), "Not available");
        let hours = |h| up_for(Some(now - chrono::Duration::hours(h)), now);
        assert_eq!(
            (hours(6).as_str(), hours(47).as_str(), hours(96).as_str()),
            ("6 h", "47 h", "4 days")
        );
    }

    #[test]
    fn the_docker_panel_counts_what_runs() {
        let facts = docker_facts(&docker());
        assert_eq!(facts[0], ("Running", "8 (6 from agents)".to_string()));
        assert_eq!(facts[3], ("Images on disk", "24.6 GB".to_string()));
        assert_eq!(facts[4], ("Volumes on disk", "8.1 GB".to_string()));
        assert_eq!(
            engine_name(&docker()).as_deref(),
            Some("Docker Engine 29.1.3")
        );
    }

    #[test]
    fn a_narrow_list_loses_the_image_then_the_graph_then_the_ports() {
        use ContainerColumn::*;
        assert_eq!(container_columns_for_width(1400).len(), 8);
        let at = |w| container_columns_for_width(w);
        assert!(!at(640).contains(&Image) && at(640).contains(&Graph));
        assert!(!at(560).contains(&Graph) && at(560).contains(&Ports));
        let narrow = at(300);
        assert_eq!(narrow, [Container, State, Now, Memory, UpFor]);
        for width in [300, 500, 700, 900, 1100] {
            assert!(at(width).len() >= at(width - 40).len());
        }
    }

    #[test]
    fn an_agents_containers_are_found_by_its_id() {
        let docker = docker();
        assert_eq!(containers_of(Some(&docker), "ag-docdb").len(), 2);
        assert_eq!(containers_of(Some(&docker), "nobody").len(), 0);
        assert_eq!(containers_of(None, "ag-docdb").len(), 0);
    }
}
