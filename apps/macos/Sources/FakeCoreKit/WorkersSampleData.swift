import Foundation
import SwitchyardKit

/// Made-up workers for the demo Core: 5 under s1, 40 under s3, 75 under s5, none under s4 and the rest;
/// s2's logs are not understood.
enum WorkersSampleData {
    static func answer(session: String, state: SessionState, started: Date, now: Date = Date()) -> WorkersAnswer {
        func ago(_ seconds: Double) -> Date { now.addingTimeInterval(-seconds) }
        func worker(_ id: String, _ title: String, parent: String = "main", kind: Worker.Kind = .subagent, model: String? = "claude-sonnet-5-6",
                    _ state: Worker.State, _ began: Double, _ ended: Double? = nil, _ activity: String? = nil) -> Worker {
            Worker(id: id, parent: parent, kind: kind, title: title, role: kind == .command ? nil : "general-purpose",
                   model: kind == .command ? nil : model, state: state, startedAt: ago(began), endedAt: ended.map(ago), activity: activity)
        }
        if session == "s2" { return WorkersAnswer(supported: false, workers: []) }
        let mainState: Worker.State = state == .waitingOnMe ? .waiting : state == .running || state == .preparing ? .running : .stopped
        var out = [Worker(id: "main", parent: nil, kind: .main, title: "Main agent", model: "claude-opus-5-6", state: mainState,
                          startedAt: started, activity: mainState == .running ? "Running tests" : nil)]
        let haiku = "claude-haiku-5-5"
        switch session {
        case "s1":
            out += [worker("a1", "Side panel", .running, 372, nil, "Editing a file"),
                    worker("a2", "Read the code", model: haiku, .done, 340, 278),
                    worker("c1", "CI checks", kind: .command, .running, 128, nil, "Running"),
                    worker("a3", "Check pictures", parent: "a1", model: haiku, .running, 40, nil, "Reading a picture")]
        case "s3":
            let jobs = ["Map the retry paths", "Read the client", "Write the failing test", "Check the backoff", "Review the diff", "Run the linter", "Update the docs", "Trace a timeout"]
            let states: [Worker.State] = [.done, .done, .running, .done, .failed, .done, .stopped, .running, .waiting, .done]
            for i in 1...40 {
                let st = states[i % states.count]
                let command = i % 9 == 0
                let parent = i <= 7 ? "main" : "w\((i - 8) % 7 + 1)"
                out.append(worker("w\(i)", i == 3
                    ? "Investigate why the retry test fails only when the whole suite runs on a slow machine and write down every cause found"
                    : "\(jobs[i % jobs.count]) \(i)", parent: parent, kind: command ? .command : .subagent, model: i % 2 == 0 ? haiku : "claude-sonnet-5-6",
                    st, 900 - Double(i) * 20, st == .running || st == .waiting ? nil : 900 - Double(i) * 20 - 75,
                    st == .running ? "Searching the code for every place that retries a request after it timed out" : nil))
            }
        case "s15":
            // What real sessions hold: a thousand, most of them finished commands, a few running, some deep.
            let running: Set = [200, 600, 990, 995]
            out += (1...999).map { i in
                let parent = i == 995 ? "w994" : i == 994 ? "w10" : i % 97 == 0 ? "w\(i - 1)" : "main"
                let agent = i == 10 || i == 994 || running.contains(i) && i != 600
                return worker("w\(i)", agent ? "Check service \(i)" : "cargo test -p crate_\(i % 13)", parent: parent,
                              kind: agent ? .subagent : .command, running.contains(i) ? .running : .done,
                              3000 - Double(i) * 2, running.contains(i) ? nil : 3000 - Double(i) * 2 - 9, running.contains(i) ? "Running the tests" : nil)
            }
        case "s5":
            out += (1...75).map { i in worker("w\(i)", "Tag volume \(i)", model: haiku, i > 72 ? .running : .done, 2000 - Double(i) * 10, i > 72 ? nil : 2000 - Double(i) * 10 - 30) }
        default:
            break
        }
        // Like Core: nothing runs inside an agent that does not.
        if mainState == .stopped {
            for i in out.indices where out[i].state == .running || out[i].state == .waiting {
                out[i].state = .stopped
                out[i].activity = nil
            }
        }
        return WorkersAnswer(supported: true, workers: out)
    }

    static func detail(worker: Worker, now: Date = Date()) -> WorkerDetail {
        let steps = ["Read the plan", "Searched for \"retry\" in the sources", "Read RetryPolicy.swift", "Ran the tests: 2 failed",
                     "Edited RetryPolicy.swift", "Ran the tests again", worker.activity ?? "Wrote a short report"]
        return WorkerDetail(task: "\(worker.title).\n\nWork only in the worktree of this task. Write the failing test first, then make it pass, and report what you changed and what you could not check.",
                            steps: steps.enumerated().map { WorkerStep(at: now.addingTimeInterval(Double($0.offset - steps.count) * 21), text: $0.element) })
    }
}
