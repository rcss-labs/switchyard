import Foundation
import SwitchyardKit

/// Invented data for the instruments on agents, for pictures and for looking at the app.
extension FakeCoreState {
    public func enableInstruments(now: Date = Date()) {
        func ago(_ minutes: Double) -> String { ISO8601DateFormatter().string(from: now.addingTimeInterval(-minutes * 60)) }
        let infra = "/Users/me/IdeaProjects/infra", json = FakeInstruments.json
        attachmentsEnabled = true

        let account = #"{"read_at":"\#(ago(1))","aws":{"state":"known","account":"123456789012","principal":"ops-readonly","region":"eu-west-1","profile":"ops","source":"Switchyard credential ops"},"kube":{"context":"prod-eu","cluster":"prod-eu","namespace":"shop"},"github":{"login":"sam-example","host":"github.com","source":"Switchyard credential git:github.com"},"git":{"name":"Sam Example","email":"sam@example.com"},"docker_context":"default","computer":"this computer","notes":["This is what the agent starts with. A command may choose another profile or context."]}"#
        let expired = #"{"read_at":"\#(ago(1))","aws":{"state":"expired","profile":"dev","region":"eu-central-1"},"computer":"this computer"}"#
        _ = try? mutate("s1") { $0.account = try? CoreJSON.decoder.decode(Account.self, from: Data(account.utf8)); $0.files = SeenCounts(read: 14, changed: 3); $0.running = 2 }
        _ = try? mutate("s2") { $0.account = try? CoreJSON.decoder.decode(Account.self, from: Data(expired.utf8)) }
        _ = try? mutate("s8") { $0.running = 1 }
        setAccountMarks([AccountMark(kind: .awsAccount, value: "123456789012", name: "production", colour: .pink),
                         AccountMark(kind: .kubeContext, value: "prod-eu", name: "prod cluster", colour: .pink)])

        editInstruments { all in
            all.offered = FakeInstruments.all
            all.account["s1"] = json(account)
            all.account["s2"] = json(expired)
            all.preview = json(#"{"read_at":"\#(ago(0))","aws":{"state":"not_asked","profile":"ops","region":"eu-west-1"},"github":{"login":"sam-example","host":"github.com"},"computer":"this computer"}"#)
            all.branches = json(#"{"repos":[{"repo":"\#(infra)","name":"infra","base":"main","fetched_at":"\#(ago(190))","rows":["#
                + #"{"session_id":"s1","branch":"DO-4631-dev-mongo-to-docdb","head":"3f2a91c","ahead":4,"behind":12,"unpushed":2,"has_remote":true,"changed":3,"untracked":1,"last_commit":{"subject":"feat: add the DocumentDB cluster for dev","at":"\#(ago(40))"}},"#
                + #"{"session_id":"s5","branch":"DO-4580-ebs-tags","head":"9d01bb2","ahead":2,"behind":0,"unpushed":0,"has_remote":true,"changed":0,"untracked":0,"last_commit":{"subject":"chore: tag the volumes <b>by owner</b>","at":"\#(ago(600))"},"pull":{"number":198,"state":"open","url":"https://github.com/acme/infra/pull/198"}},"#
                + #"{"session_id":"s2","branch":"DO-4702-certs-תעודות","head":"77aa001","has_remote":false,"changed":1,"untracked":0,"in_progress":"a rebase is not finished","same_branch_as":["s8"],"merged_by":"s5"},"#
                + #"{"session_id":"s6","has_remote":false}]},"#
                + #"{"repo":"/srv/ci-tools","host":"build-box","name":"ci-tools","base":"main","rows":[{"session_id":"s8","head":"c41d9e0","ahead":1,"behind":0,"has_remote":true,"unpushed":0,"changed":0,"untracked":2}],"error":"git fetch failed: could not read from the remote"}],"not_listed":["old-box"]}"#)
            all.running = json(#"{"rows":["#
                + #"{"id":"local:4021:1","kind":"process","name":"node","chain":["npm","node"],"ports":[{"port":5173,"address":"127.0.0.1"}],"since":"\#(ago(90))","memory_bytes":182452224,"session_id":"s1","session_name":"Move dev Mongo to DocumentDB","session_state":"running","by":"mark","below":2},"#
                + #"{"id":"container:5be21c","kind":"container","name":"shop-db","ports":[{"port":5432,"address":"127.0.0.1"}],"since":"\#(ago(300))","session_id":"s1","session_name":"Move dev Mongo to DocumentDB","session_state":"running","by":"container","container":{"name":"shop-db","image":"postgres:16.4"}},"#
                + #"{"id":"build-box:881:2","host":"build-box","kind":"process","name":"python3","ports":[{"port":8000,"address":"0.0.0.0","open_to_network":true}],"since":"\#(ago(2900))","memory_bytes":31457280,"session_id":"s-gone","ended_at":"\#(ago(1500))","by":"mark","can_force":true},"#
                + #"{"id":"local:5120:3","kind":"process","name":"esbuild","ports":[],"since":"\#(ago(200))","session_id":"s8","by":"folder"}],"not_listed":["old-box"]}"#)
            all.files["s1"] = json(#"{"tool":"claude","reads_known":true,"since":"\#(ago(95))","read":[{"path":"terraform/mongo.tf","times":3},{"path":"terraform/variables.tf","times":1,"partial":true},{"path":"/etc/hosts","times":1,"workers":["Explore"]}],"changed":[{"path":"terraform/mongo.tf","times":2},{"path":".terraform.lock.hcl","times":0,"by_command":true}],"created":[{"path":"terraform/docdb.tf","times":1}],"unread_changed":[".terraform.lock.hcl"],"never":["terraform/backend.tf","terraform/outputs.tf","docs/קרא אותי <b>.md","scripts/a\nb.sh"],"never_total":41,"more":{"read":11}}"#)
            all.files["s2"] = json(#"{"tool":"codex","reads_known":false,"read":[],"changed":[{"path":"certs/ca.pem","times":1}],"created":[],"unread_changed":[],"never":[],"never_total":0}"#)
            all.toolbox["s1"] = json(#"{"state":"ready","read_at":"\#(ago(3))","tools":[{"name":"git","agent":{"path":"/usr/bin/git","version":"git version 2.47.0"},"terminal":{"path":"/usr/bin/git","version":"git version 2.47.0"}},{"name":"node","agent":{"path":"/usr/local/bin/node","version":"v20.11.0"},"terminal":{"path":"/Users/me/.nvm/versions/node/v22.3.0/bin/node","version":"v22.3.0"},"differs":true},{"name":"terraform","terminal":{"path":"/opt/homebrew/bin/terraform","version":"Terraform v1.9.8"},"differs":true},{"name":"helm","agent":{"path":"/usr/local/bin/helm","problem":"no answer in 5 seconds"},"differs":true}],"path":{"agent":["/usr/local/bin","/usr/bin","/bin"],"terminal":["/Users/me/.nvm/versions/node/v22.3.0/bin","/opt/homebrew/bin","/usr/local/bin","/usr/bin","/bin"]},"variables":[{"name":"AWS_PROFILE","source":"from your shell","differs":true},{"name":"GH_TOKEN","source":"credential git:github.com","only_agent":true},{"name":"HOME","source":"from your shell"},{"name":"SWITCHYARD_SESSION_ID","source":"from Switchyard","only_agent":true}],"notes":["Shell functions and aliases are not tools and are not listed."]}"#)
            all.toolbox["s2"] = json(#"{"state":"not_known","tools":[],"path":{"agent":[],"terminal":[]},"variables":[],"notes":["Switchyard on this computer could not ask."]}"#)
            all.bundles["s1"] = [
                json(#"{"id":"b1","name":"support-bundle","path":".switchyard/bundles/support-bundle","state":"ready","files":1240,"bytes":318767104,"from":"\#(ago(900))","to":"\#(ago(420))","folders":[{"path":"var/log","files":900,"bytes":301989888},{"path":"etc","files":340,"bytes":16777216}],"errors":[{"path":"var/log/api.log","errors":214,"warnings":31},{"path":"var/log/worker.log","errors":12,"warnings":4}],"largest":[{"path":"var/log/api.log","bytes":104857600}],"left_out":[{"reason":"leaves_folder","count":1,"names":["../out.txt"]},{"reason":"link","count":2,"names":["latest","etc/<b>x</b>"]}],"stopped":"stopped at 2 GB: 412 entries were not unpacked","counted":{"done":1900,"total":3000},"notes":["The agent can read everything in this bundle."]}"#),
                json(#"{"id":"b2","name":"dump","path":".switchyard/bundles/dump","state":"unpacking","done":1240,"total":3000,"files":1240,"bytes":52428800}"#),
                json(#"{"id":"b3","name":"core.7z","path":".switchyard/attachments/core.7z","state":"given_as_is","reason":"Switchyard cannot unpack a .7z archive: the agent got the file as it is.","files":1,"bytes":7340032}"#),
            ]
        }
        _ = try? mutateItem("i1") { item in
            var detail = item.detail ?? ItemDetail(typeLabel: "Task")
            detail.sections.append(ItemSection("Attachments", count: "1", links: [
                (try! CoreJSON.decoder.decode(ItemLink.self, from: Data(#"{"title":"mongo-support-bundle.tar.gz","attachment_id":"att-1"}"#.utf8)))]))
            item.detail = detail
        }
    }

    private func setAccountMarks(_ marks: [AccountMark]) {
        lock.withLock { settings.askAwsIdentity = true; settings.accountMarks = marks; settings.toolboxNames = ["kustomize"] }
    }
}
