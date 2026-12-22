import Foundation
import SwitchyardKit

// Sample containers, served through machine.status like a real Core would (docs/api.md, "Containers").

extension FakeCoreState {
    private struct SampleContainer {
        let id: String, name: String, image: String, project: String, service: String
        let relation: ContainerRelation, session: String?, health: ContainerHealth
        let cpu: Double, memoryGB: Double, limitGB: Double?, diskMB: Double, networkMB: Double
        let ports: [String], folder: String, mounts: [String], volumes: [String], minutes: Double, restarts: UInt32
    }

    private static let sampleContainers: [SampleContainer] = [
        .init(id: "3f9c1a7be204", name: "retry-postgres-1", image: "postgres:18-alpine", project: "retry", service: "postgres", relation: .ownFolder, session: "s3", health: .healthy,
              cpu: 4.2, memoryGB: 0.61, limitGB: 2, diskMB: 3.1, networkMB: 0.2, ports: ["5433 -> 5432"], folder: "/Users/me/switchyard/worktrees/infra/review-retry-logic", mounts: [], volumes: ["retry_pgdata"], minutes: 42, restarts: 0),
        .init(id: "a81d55e0c9f2", name: "retry-api-1", image: "retry-api:dev", project: "retry", service: "api", relation: .ownFolder, session: "s3", health: .unhealthy,
              cpu: 3.1, memoryGB: 0.38, limitGB: 1, diskMB: 0.2, networkMB: 0.4, ports: ["8081 -> 8080"], folder: "/Users/me/switchyard/worktrees/infra/review-retry-logic", mounts: ["/Users/me/switchyard/worktrees/infra/review-retry-logic/services/api -> /app"], volumes: [], minutes: 41, restarts: 3),
        .init(id: "77b0de91f3aa", name: "retry-valkey-1", image: "valkey/valkey:9-alpine", project: "retry", service: "valkey", relation: .ownFolder, session: "s3", health: .healthy,
              cpu: 0.4, memoryGB: 0.05, limitGB: 1, diskMB: 0, networkMB: 0.1, ports: ["6380 -> 6379"], folder: "/Users/me/switchyard/worktrees/infra/review-retry-logic", mounts: [], volumes: [], minutes: 42, restarts: 0),
        .init(id: "c2e4471d08b6", name: "docdb-mongo-1", image: "mongo:8.2", project: "docdb", service: "mongo", relation: .ownFolder, session: "s1", health: .healthy,
              cpu: 1.3, memoryGB: 1.42, limitGB: 4, diskMB: 0.6, networkMB: 0, ports: ["27018 -> 27017"], folder: "/Users/me/switchyard/worktrees/infra/mongo-to-documentdb", mounts: [], volumes: ["docdb_data"], minutes: 380, restarts: 0),
        .init(id: "e90a3bc6157d", name: "docdb-localstack-1", image: "localstack/localstack:4", project: "docdb", service: "localstack", relation: .ownFolder, session: "s1", health: .none,
              cpu: 0.8, memoryGB: 0.74, limitGB: nil, diskMB: 0.1, networkMB: 0, ports: ["4566 -> 4566"], folder: "/Users/me/switchyard/worktrees/infra/mongo-to-documentdb", mounts: ["/Users/me/switchyard/worktrees/infra/mongo-to-documentdb/localstack -> /etc/localstack"], volumes: [], minutes: 380, restarts: 0),
        .init(id: "51f7c08e2b9d", name: "ci-tools-jenkins-1", image: "jenkins/jenkins:2.541-lts", project: "ci-tools", service: "jenkins", relation: .repository, session: "s2", health: .healthy,
              cpu: 2.2, memoryGB: 1.86, limitGB: 4, diskMB: 0.4, networkMB: 0, ports: ["8090 -> 8080", "50000 -> 50000"], folder: "/Users/me/IdeaProjects/ci-tools", mounts: ["/Users/me/IdeaProjects/ci-tools/casc -> /var/jenkins_home/casc"], volumes: ["jenkins_home"], minutes: 1560, restarts: 0),
        .init(id: "08d2ba6e94c1", name: "monitoring-grafana-1", image: "grafana/grafana:12.3.1", project: "monitoring", service: "grafana", relation: .none, session: nil, health: .healthy,
              cpu: 0.5, memoryGB: 0.21, limitGB: nil, diskMB: 0, networkMB: 0, ports: ["3000 -> 3000"], folder: "/Users/me/homelab/monitoring", mounts: [], volumes: ["grafana_data"], minutes: 5760, restarts: 0),
        .init(id: "bd6613f0a75e", name: "monitoring-prometheus-1", image: "prom/prometheus:v3.8.0", project: "monitoring", service: "prometheus", relation: .none, session: nil, health: .none,
              cpu: 1.1, memoryGB: 0.47, limitGB: nil, diskMB: 0.8, networkMB: 0.1, ports: ["9090 -> 9090"], folder: "/Users/me/homelab/monitoring", mounts: ["/Users/me/homelab/monitoring/prometheus.yml -> /etc/prometheus/prometheus.yml"], volumes: ["prometheus_data"], minutes: 5760, restarts: 0),
    ]

    /// What `docker` holds in machine.status. `samples` and `step` describe the machine's own history, which each container's line follows.
    func dockerStatus(samples: Int, step: TimeInterval, now: Date) -> DockerStatus? {
        let (scenario, stopped) = lock.withLock { (dockerScenario, stoppedContainers) }
        let gib = 1_073_741_824.0
        switch scenario {
        case .absent: return nil
        case .notInstalled: return DockerStatus(state: .notInstalled)
        case .notRunning: return DockerStatus(state: .notRunning)
        case .noAccess: return DockerStatus(state: .noAccess)
        case .empty: return DockerStatus(state: .running, name: "Docker Desktop", version: "29.3.1", imagesBytes: 24_600_000_000, volumesBytes: 8_100_000_000)
        case .running:
            let containers = Self.sampleContainers.filter { !stopped.contains($0.id) }.map { c -> MachineContainer in
                let seed = Double(c.name.unicodeScalars.reduce(0) { $0 + Int($1.value) })
                let ran = min(samples, Int(c.minutes * 60 / step))   // a container started 42 minutes ago has no earlier line
                let history: [Double?] = (0..<samples).map { i in
                    guard i >= samples - ran else { return nil }
                    let x = Double(i) / Double(samples) * 80
                    let wave = 0.75 + 0.35 * sin(x * 0.31 + seed) + 0.25 * sin(x * 0.83 + seed * 0.7)
                    return i == samples - 1 ? c.cpu : max(0, c.cpu * wave * ((Int(x) + Int(seed)) % 19 == 0 ? 2 : 1))
                }
                return MachineContainer(id: c.id, name: c.name, image: c.image, project: c.project, service: c.service, sessionId: c.session,
                                        relation: c.relation, health: c.health,
                                        load: Load(cpuPercent: c.cpu, memoryBytes: UInt64(c.memoryGB * gib), diskBytesPerSecond: c.diskMB * 1e6, networkBytesPerSecond: c.networkMB * 1e6),
                                        memoryLimitBytes: c.limitGB.map { UInt64($0 * gib) }, cpuHistory: history, ports: c.ports, folder: c.folder,
                                        mounts: c.mounts, volumes: c.volumes, startedAt: now.addingTimeInterval(-c.minutes * 60), restarts: c.restarts)
            }
            return DockerStatus(state: .running, name: "Docker Desktop", version: "29.3.1", imagesBytes: 24_600_000_000, volumesBytes: 8_100_000_000,
                                containers: containers)
        }
    }
}
