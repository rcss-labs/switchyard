import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct InsightModelsTests {
    @Test func decodesUsageHistoryWithNullsAndUnknownFields() throws {
        let json = """
        {"from":"2026-11-23","to":"2026-12-22","times_since":"2026-12-22T08:00:00Z","future_field":1,
         "entries":[{"day":"2026-12-22","session_id":"s1","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":2,"cache_read_tokens":3,"cache_write_tokens":4,"estimated_cost_usd":0.5,"unpriced_models":["x-model"]}},
                    {"day":"2026-12-21","session_id":"s1","model":null,"usage":{"input_tokens":5,"output_tokens":6,"cache_read_tokens":0,"cache_write_tokens":0,"estimated_cost_usd":0.25,"unpriced_models":[]}}],
         "sessions":[{"id":"s1","name":"Move dev Mongo","agent":"claude","repo":null,"state":null,"created_at":"2026-12-20T10:00:00Z","ended_at":null,
                      "worked_seconds":null,"waited_seconds":null,"approvals_allowed":3,"approvals_denied":1,"pull_request":true}]}
        """
        let h = try CoreJSON.decoder.decode(UsageHistory.self, from: Data(json.utf8))
        #expect(h.from == CalendarDay(year: 2026, month: 11, day: 23))
        #expect(h.timesSince != nil)
        #expect(h.entries.count == 2)
        #expect(h.entries[1].model == nil)
        #expect(h.entries[0].usage.unpricedModels == ["x-model"])
        #expect(h.sessions[0].repo == nil && h.sessions[0].state == nil && h.sessions[0].workedSeconds == nil)
        #expect(h.sessions[0].pullRequest)
    }

    @Test func oneUnreadableSessionDoesNotHideTheRest() throws {
        let json = """
        {"from":"2026-12-22","to":"2026-12-22","times_since":null,"entries":[],
         "sessions":[{"id":"a","name":"A","agent":"some-new-agent","created_at":"2026-12-20T10:00:00Z","approvals_allowed":0,"approvals_denied":0,"pull_request":false},
                     {"id":"b","name":"B","agent":"codex","state":"a_future_state","created_at":"2026-12-20T10:00:00Z","approvals_allowed":0,"approvals_denied":0,"pull_request":false}]}
        """
        let h = try CoreJSON.decoder.decode(UsageHistory.self, from: Data(json.utf8))
        #expect(h.sessions.map(\.id) == ["b"])
        #expect(h.sessions[0].state == nil)
    }

    @Test func decodesMachineStatusWithUnreportedFigures() throws {
        let json = """
        {"cores":12,"memory_total_bytes":38654705664,"disk_free_bytes":null,"interval_seconds":10,
         "history":[{"at":"2026-12-22T10:00:00Z","total":{"cpu_percent":47.0,"memory_bytes":1,"disk_bytes_per_second":null,"network_bytes_per_second":3.0},
                     "sessions":{"s1":{"cpu_percent":27.0,"memory_bytes":null}}}],
         "sessions":[{"session_id":"s1","processes":[{"name":"cargo","count":2,"cpu_percent":17.0,"memory_bytes":1}],"process_count":9,"folder_bytes":null}],
         "today":null}
        """
        let m = try CoreJSON.decoder.decode(MachineStatus.self, from: Data(json.utf8))
        #expect(m.cores == 12 && m.diskFreeBytes == nil && m.today == nil)
        #expect(m.history[0].total.diskBytesPerSecond == nil)
        #expect(m.history[0].sessions["s1"]?.cpuPercent == 27)
        #expect(m.history[0].sessions["s1"]?.networkBytesPerSecond == nil)
        #expect(m.sessions[0].processes[0].count == 2 && m.sessions[0].folderBytes == nil)
    }

    @Test func emptyHistoryAndMissingListsDecode() throws {
        let m = try CoreJSON.decoder.decode(MachineStatus.self, from: Data(#"{"cores":4,"memory_total_bytes":1,"interval_seconds":10}"#.utf8))
        #expect(m.history.isEmpty && m.sessions.isEmpty)
    }

    @Test func toolFileKindsAndContentDecode() throws {
        let json = #"{"file":{"id":"claude-memory","agent":"claude","kind":"instructions","name":"CLAUDE.md","path":"/h/.claude/CLAUDE.md","exists":false,"modified_at":null,"size":0,"problem":null},"content":"secret text","revision":null}"#
        let c = try CoreJSON.decoder.decode(ToolFileContent.self, from: Data(json.utf8))
        #expect(c.file.kind == .instructions && !c.file.exists && c.revision == nil)
        #expect(!"\(c)".contains("secret text"), "content can hold secrets and must not reach a log")
    }

    @Test func calendarDayParsesOrdersAndPrints() {
        let a = CalendarDay("2026-12-09")!, b = CalendarDay("2026-12-22")!
        #expect(a < b && "\(a)" == "2026-12-09")
        #expect(CalendarDay("22.12.2026") == nil)
    }
}
