//! The answers of Docker, read into only what Core reports. Fields that are not named here are
//! dropped while parsing: above all `Config.Env` and `Config.Cmd` of a container, which hold
//! secrets and are never read, kept, logged or sent.

use serde::{Deserialize, Deserializer};
use std::collections::HashMap;

/// Docker says `null` where it means "none" (a list, a text): that is the default, not an error.
fn null_is_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct ListItem {
    #[serde(deserialize_with = "null_is_default")]
    pub id: String,
    #[serde(deserialize_with = "null_is_default")]
    pub names: Vec<String>,
    #[serde(deserialize_with = "null_is_default")]
    pub image: String,
    pub labels: Option<HashMap<String, String>>,
    #[serde(deserialize_with = "null_is_default")]
    pub ports: Vec<PortItem>,
    #[serde(deserialize_with = "null_is_default")]
    pub mounts: Vec<MountItem>,
    #[serde(deserialize_with = "null_is_default")]
    pub state: String,
    #[serde(deserialize_with = "null_is_default")]
    pub status: String,
    #[serde(deserialize_with = "null_is_default")]
    pub health: ListHealth,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct ListHealth {
    #[serde(deserialize_with = "null_is_default")]
    pub status: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct PortItem {
    /// The address of this computer it is published on.
    #[serde(rename = "IP")]
    pub ip: Option<String>,
    pub private_port: u32,
    pub public_port: Option<u32>,
    #[serde(rename = "Type")]
    #[serde(deserialize_with = "null_is_default")]
    pub kind: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct MountItem {
    #[serde(rename = "Type")]
    #[serde(deserialize_with = "null_is_default")]
    pub kind: String,
    pub name: Option<String>,
    #[serde(deserialize_with = "null_is_default")]
    pub source: String,
    #[serde(deserialize_with = "null_is_default")]
    pub destination: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Inspected {
    pub state: InspectState,
    pub restart_count: u64,
    pub host_config: InspectHostConfig,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct InspectState {
    pub started_at: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct InspectHostConfig {
    pub memory: i64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Version {
    pub version: String,
    pub platform: VersionPlatform,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct VersionPlatform {
    pub name: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Info {
    #[serde(rename = "NCPU")]
    pub ncpu: u32,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Stats {
    pub cpu_stats: CpuStats,
    pub memory_stats: MemoryStats,
    pub networks: Option<HashMap<String, NetStats>>,
    pub blkio_stats: BlkioStats,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct CpuStats {
    pub cpu_usage: CpuUsage,
    pub system_cpu_usage: Option<u64>,
    pub online_cpus: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct CpuUsage {
    pub total_usage: u64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct MemoryStats {
    pub usage: Option<u64>,
    pub stats: MemoryDetail,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct MemoryDetail {
    pub inactive_file: Option<u64>,
    pub total_inactive_file: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct NetStats {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct BlkioStats {
    pub io_service_bytes_recursive: Option<Vec<BlkioEntry>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct BlkioEntry {
    pub op: String,
    pub value: u64,
}

impl Stats {
    pub fn network_bytes(&self) -> Option<u64> {
        let nets = self.networks.as_ref()?;
        Some(nets.values().fold(0u64, |s, n| {
            s.saturating_add(n.rx_bytes).saturating_add(n.tx_bytes)
        }))
    }

    pub fn disk_bytes(&self) -> Option<u64> {
        let entries = self.blkio_stats.io_service_bytes_recursive.as_ref()?;
        Some(
            entries
                .iter()
                .filter(|e| e.op.eq_ignore_ascii_case("read") || e.op.eq_ignore_ascii_case("write"))
                .fold(0u64, |s, e| s.saturating_add(e.value)),
        )
    }
}

/// `GET /system/df`, in the form of the engine's older and newer versions.
#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct DiskUsage {
    pub layers_size: Option<i64>,
    #[serde(deserialize_with = "null_is_default")]
    pub images: Vec<DfImage>,
    pub volumes: Option<Vec<DfVolume>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct DfImage {
    pub size: i64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct DfVolume {
    pub usage_data: Option<DfUsage>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct DfUsage {
    pub size: i64,
}

impl DiskUsage {
    pub fn images_bytes(&self) -> Option<u64> {
        match self.layers_size {
            Some(n) if n >= 0 => Some(n as u64),
            _ => {
                let sum: i64 = self.images.iter().map(|i| i.size.max(0)).sum();
                (!self.images.is_empty()).then_some(sum as u64)
            }
        }
    }

    pub fn volumes_bytes(&self) -> Option<u64> {
        let volumes = self.volumes.as_ref()?;
        if volumes.is_empty() {
            return Some(0);
        }
        // a size of -1 is a volume Docker has not measured; when none was, nothing is known
        let measured: Vec<u64> = volumes
            .iter()
            .filter_map(|v| v.usage_data.as_ref())
            .filter(|u| u.size >= 0)
            .map(|u| u.size as u64)
            .collect();
        (!measured.is_empty()).then(|| measured.iter().sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_usage_says_null_for_what_it_did_not_measure() {
        let df: DiskUsage =
            serde_json::from_str(r#"{"LayersSize":0,"Images":null,"Volumes":null}"#).unwrap();
        assert_eq!((df.images_bytes(), df.volumes_bytes()), (Some(0), None));
        let df: DiskUsage = serde_json::from_str(
            r#"{"LayersSize":5,"Images":[],"Volumes":[{"UsageData":{"Size":-1}},{"UsageData":null}]}"#,
        )
        .unwrap();
        assert_eq!(df.volumes_bytes(), None, "no volume was measured");
        let df: DiskUsage = serde_json::from_str(
            r#"{"Images":[{"Size":7}],"Volumes":[{"UsageData":{"Size":-1}},{"UsageData":{"Size":50}}]}"#,
        )
        .unwrap();
        assert_eq!((df.images_bytes(), df.volumes_bytes()), (Some(7), Some(50)));
    }
}
