//! What Docker reports, turned into the figures of the contract. Pure functions.

use std::time::Duration;
use switchyard_proto::ContainerHealth;

/// The counters of one `stats` answer that the processor share needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuSample {
    pub container_ns: u64,
    pub system_ns: Option<u64>,
    /// The cores of the engine's own machine (on a Mac: its virtual machine).
    pub online_cpus: Option<u32>,
}

/// The processor time of a container as a share of the WHOLE computer, 0 to 100.
///
/// Docker counts per core and against the cores of the machine it runs in, so a container that
/// keeps one core busy shows 100 % there, whether that is a quarter of the computer or a twelfth.
/// Here the cores it used are divided by the cores of this computer. `None` when a counter went
/// backwards (the container or the engine restarted).
pub fn cpu_percent(
    prev: &CpuSample,
    cur: &CpuSample,
    wall: Duration,
    host_cores: u32,
) -> Option<f64> {
    let container = cur.container_ns.checked_sub(prev.container_ns)? as f64;
    let host_cores = f64::from(host_cores.max(1));
    let engine_cores = f64::from(cur.online_cpus.unwrap_or(host_cores as u32).max(1));
    let cores_used = match (prev.system_ns, cur.system_ns) {
        (Some(before), Some(now)) if now < before => return None,
        (Some(before), Some(now)) if now > before => {
            container / (now - before) as f64 * engine_cores
        }
        _ if wall.is_zero() => return None,
        _ => container / (wall.as_secs_f64() * 1e9),
    };
    Some((cores_used / host_cores * 100.0).clamp(0.0, 100.0))
}

/// Memory as `docker stats` shows it: without the page cache the kernel can take back.
pub fn memory_without_cache(
    usage: Option<u64>,
    inactive_file: Option<u64>,
    total_inactive_file: Option<u64>,
) -> Option<u64> {
    let usage = usage?;
    let cache = total_inactive_file.or(inactive_file).unwrap_or(0);
    Some(if cache < usage { usage - cache } else { usage })
}

/// Bytes per second between two readings of a counter; `None` when it went backwards.
pub fn per_second(prev: u64, cur: u64, wall: Duration) -> Option<f64> {
    if wall.is_zero() {
        return None;
    }
    Some(cur.checked_sub(prev)? as f64 / wall.as_secs_f64())
}

/// From the human text of `docker ps`: "Up 2 hours (unhealthy)".
pub fn health_of(status: &str) -> ContainerHealth {
    if status.ends_with("(healthy)") {
        ContainerHealth::Healthy
    } else if status.ends_with("(unhealthy)") {
        ContainerHealth::Unhealthy
    } else if status.ends_with("(health: starting)") {
        ContainerHealth::Starting
    } else {
        ContainerHealth::None
    }
}

/// Text from Docker is untrusted: no control characters, a bounded length.
pub fn clean(text: &str, max_chars: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect()
}

/// "Docker Desktop 4.52.0 (210994)" is "Docker Desktop".
pub fn engine_name(platform: &str) -> String {
    let words: Vec<&str> = platform.split_whitespace().collect();
    let name: Vec<&str> = words
        .iter()
        .copied()
        .take_while(|w| !w.starts_with(|c: char| c.is_ascii_digit()))
        .collect();
    if name.is_empty() {
        "Docker".into()
    } else {
        clean(&name.join(" "), 80)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(container_s: f64, system_s: Option<f64>, cpus: Option<u32>) -> CpuSample {
        CpuSample {
            container_ns: (container_s * 1e9) as u64,
            system_ns: system_s.map(|s| (s * 1e9) as u64),
            online_cpus: cpus,
        }
    }

    #[test]
    fn processor_share_is_of_the_whole_computer_not_of_a_core() {
        let wall = Duration::from_secs(10);
        // Linux, 8 cores, the container used 2 core-seconds in 10 s: a fifth of a core.
        let (a, b) = (
            sample(100.0, Some(1000.0), Some(8)),
            sample(102.0, Some(1080.0), Some(8)),
        );
        let p = cpu_percent(&a, &b, wall, 8).unwrap();
        assert!((p - 2.5).abs() < 1e-9, "{p}");
        // Docker Desktop on a 12-core Mac with a 4-core VM: one core kept busy is 100 % for
        // `docker stats`, but a twelfth of the computer.
        let (a, b) = (
            sample(0.0, Some(500.0), Some(4)),
            sample(10.0, Some(540.0), Some(4)),
        );
        let p = cpu_percent(&a, &b, wall, 12).unwrap();
        assert!((p - 100.0 / 12.0).abs() < 1e-9, "{p}");
    }

    #[test]
    fn without_a_system_counter_the_clock_is_used() {
        let (a, b) = (sample(1.0, None, Some(4)), sample(6.0, None, Some(4)));
        let p = cpu_percent(&a, &b, Duration::from_secs(10), 4).unwrap();
        assert!((p - 12.5).abs() < 1e-9, "{p}");
        assert_eq!(cpu_percent(&a, &b, Duration::ZERO, 4), None);
    }

    #[test]
    fn a_counter_that_goes_backwards_is_not_known_and_a_share_never_passes_100() {
        let wall = Duration::from_secs(10);
        let (a, b) = (
            sample(50.0, Some(900.0), Some(2)),
            sample(3.0, Some(940.0), Some(2)),
        );
        assert_eq!(cpu_percent(&a, &b, wall, 2), None);
        // the engine restarted: its own clock is back at the start
        let (a, b) = (
            sample(5.0, Some(900.0), Some(2)),
            sample(6.0, Some(10.0), Some(2)),
        );
        assert_eq!(cpu_percent(&a, &b, wall, 2), None);
        // more time used than the machine has: rounding of the readings, not 130 %
        let (a, b) = (sample(0.0, None, Some(2)), sample(26.0, None, Some(2)));
        assert_eq!(cpu_percent(&a, &b, wall, 2), Some(100.0));
    }

    #[test]
    fn memory_leaves_out_the_page_cache_like_docker_stats() {
        assert_eq!(memory_without_cache(Some(1000), Some(300), None), Some(700));
        // cgroup v1 names it differently, and that name wins
        assert_eq!(
            memory_without_cache(Some(1000), Some(300), Some(400)),
            Some(600)
        );
        // a cache larger than the usage is a reading that does not fit: keep the usage
        assert_eq!(
            memory_without_cache(Some(1000), Some(1000), None),
            Some(1000)
        );
        assert_eq!(memory_without_cache(Some(1000), None, None), Some(1000));
        assert_eq!(memory_without_cache(None, Some(5), None), None);
    }

    #[test]
    fn a_rate_is_not_negative() {
        assert_eq!(per_second(100, 1100, Duration::from_secs(2)), Some(500.0));
        assert_eq!(per_second(1100, 100, Duration::from_secs(2)), None);
        assert_eq!(per_second(1, 2, Duration::ZERO), None);
    }

    #[test]
    fn health_is_read_from_the_end_of_the_status() {
        use ContainerHealth::*;
        for (text, health) in [
            ("Up 2 hours (healthy)", Healthy),
            ("Up About an hour (unhealthy)", Unhealthy),
            ("Up 3 seconds (health: starting)", Starting),
            ("Up 5 minutes", None),
            ("Up 5 minutes (Paused)", None),
            ("", None),
        ] {
            assert_eq!(health_of(text), health, "{text}");
        }
    }

    #[test]
    fn text_from_docker_loses_control_characters_and_length() {
        assert_eq!(clean("web\u{1b}[31m-1\n\r\t\0", 300), "web[31m-1");
        assert_eq!(clean(&"é".repeat(400), 300).chars().count(), 300);
        assert_eq!(clean("ok", 300), "ok");
    }

    #[test]
    fn the_engine_name_has_no_version() {
        assert_eq!(
            engine_name("Docker Desktop 4.52.0 (210994)"),
            "Docker Desktop"
        );
        assert_eq!(
            engine_name("Docker Engine - Community"),
            "Docker Engine - Community"
        );
        assert_eq!(engine_name("  "), "Docker");
    }
}
