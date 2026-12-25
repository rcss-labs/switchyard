import Foundation
import Testing
@testable import SwitchyardKit

/// The words and rules of the AWS source (docs/api.md, "AWS" and "AWS items"), with invented accounts only.
@Suite struct AwsRulesTests {
    private func profile(_ name: String, _ account: String, on: Bool, command: String? = nil) -> AwsProfile {
        AwsProfile(name: name, accountId: account, on: on, problem: command == nil ? nil : "The SSO login is expired.", command: command)
    }
    private var four: [AwsProfile] {
        [profile("production", "111111111111", on: true), profile("staging", "222222222222", on: true),
         profile("production-admin", "111111111111", on: false), profile("sandbox", "333333333333", on: false)]
    }
    private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T { try CoreJSON.decoder.decode(T.self, from: Data(json.utf8)) }
    private func json<T: Encodable>(_ value: T) throws -> String { String(decoding: try CoreJSON.encoder.encode(value), as: UTF8.self) }

    @Test func theListOfProfilesIsReadAsCoreAnswersIt() throws {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appending(path: "../../../../crates/proto/tests/fixtures/aws_profiles.json")
        let answer = try CoreJSON.decoder.decode(AwsProfiles.self, from: Data(contentsOf: url))
        #expect(answer.profiles.map(\.name) == ["production", "staging", "production-admin", "sandbox"])
        #expect(answer.profiles[1].command == "aws sso login --profile staging")
        #expect(answer.profiles[2].sameAs == "production")
        #expect(answer.regions == ["eu-west-1", "eu-central-1", "us-east-1"])
        #expect(answer.roundSeconds == 120 && answer.costPerMonthUsd == 0.6 && answer.nextCostCheck != nil)
    }

    // MARK: The saved object

    @Test func aSettingWithoutFieldsMeansTheDefaults() throws {
        let aws = try decode(AwsSettings.self, "{}")
        #expect(aws == AwsSettings())
        #expect(aws.alarms && aws.costs && aws.costMinUsd == 5 && aws.tagKey.isEmpty && aws.tagValue.isEmpty)
        #expect(aws.regions.isEmpty && aws.costProfiles.isEmpty)
    }

    @Test func whatIsNotKnownIsSentBack() throws {
        var aws = try decode(AwsSettings.self, #"{"later":{"a":1},"profiles":[{"name":"production","on":true,"later":2}]}"#)
        aws.tagKey = "switchyard"
        aws.turn("production", on: false, among: four)
        let sent = try json(aws)
        #expect(sent.contains(#""later":{"a":1}"#))
        #expect(sent.contains(#"{"later":2,"name":"production","on":false}"#))
        // Sent whole.
        for key in ["regions", "alarms", "tag_key", "tag_value", "costs", "cost_profiles", "cost_min_usd", "profiles"] { #expect(sent.contains("\"\(key)\":")) }
    }

    @Test func settingsWithoutAwsSendNone() throws {
        #expect(try decode(CoreSettings.self, "{}").aws == nil)
        #expect(!(try json(CoreSettings())).contains("\"aws\""))
    }

    @Test func aSwitchSavesThatProfileAndKeepsTheOthers() throws {
        var aws = try decode(AwsSettings.self, #"{"profiles":[{"name":"gone","on":false}]}"#)
        aws.turn("sandbox", on: true, among: four)
        #expect(aws.choices == ["gone": false, "sandbox": true])
        #expect(aws.isOn(four[3]) && aws.isOn(four[0]))
    }

    @Test func aSecondProfileOfAnAccountTakesThePlaceOfTheFirst() {
        var aws = AwsSettings()
        #expect(aws.sameAccount(as: four[2], among: four) == "production")
        aws.turn("production-admin", on: true, among: four)
        #expect(aws.choices == ["production-admin": true, "production": false])
        #expect(aws.sameAccount(as: four[0], among: four) == "production-admin")
        #expect(aws.sameAccount(as: four[2], among: four) == nil)
        #expect(aws.sameAccount(as: four[3], among: four) == nil)
    }

    @Test func onlyWhatWasChangedGoesOnTopOfWhatIsStored() throws {
        var old = CoreSettings(), mine = CoreSettings(), now = CoreSettings()
        old.aws = try decode(AwsSettings.self, #"{"profiles":[{"name":"sandbox","on":false}]}"#)
        mine.aws = old.aws
        mine.aws?.tagKey = "switchyard"
        mine.aws?.turn("staging", on: false, among: four)
        now.aws = try decode(AwsSettings.self, #"{"cost_min_usd":9,"later":true,"profiles":[{"name":"sandbox","on":true}]}"#)
        let merged = try #require(mine.rebased(from: old, onto: now).aws)
        #expect(merged.tagKey == "switchyard" && merged.costMinUsd == 9)
        #expect(merged.choices == ["sandbox": true, "staging": false])
        #expect(try json(merged).contains(#""later":true"#))
        // Nothing edited: what is stored stays.
        #expect(old.rebased(from: old, onto: now).aws == now.aws)
    }

    @Test func theProfilesAskedAboutCosts() {
        var aws = AwsSettings()
        #expect(aws.asksCosts("production", among: four) && !aws.asksCosts("sandbox", among: four))
        aws.askCosts("staging", false, among: four)
        #expect(aws.costProfiles == ["production"])
        // The last one cannot go: an empty list means all.
        #expect(!aws.canStopAsking("production", among: four))
        aws.askCosts("staging", true, among: four)
        #expect(aws.costProfiles.isEmpty)
        // A choice about a profile that is off stays.
        aws.costProfiles = ["sandbox", "production"]
        aws.askCosts("staging", true, among: four)
        #expect(aws.costProfiles == ["sandbox", "production", "staging"])
    }

    // MARK: The amount

    @Test(arguments: [("0", 0.0), ("2.5", 2.5), (" 5 ", 5.0), (".5", 0.5)])
    func anAmountIsTaken(text: String, amount: Double) {
        #expect(AwsAmount.parse(text, locale: Locale(identifier: "en_US")) == amount)
    }

    @Test func aCommaIsTakenWhereTheLocaleWritesOne() {
        #expect(AwsAmount.parse("2,5", locale: Locale(identifier: "de_DE")) == 2.5)
        #expect(AwsAmount.parse("2.5", locale: Locale(identifier: "de_DE")) == 2.5)
        #expect(AwsAmount.parse("2,5", locale: Locale(identifier: "en_US")) == nil)
    }

    @Test(arguments: ["", "five", "-1", "-0", "1e3", "inf", "nan", "1.2.3", "$5", "."])
    func whatIsNoAmountIsRefused(text: String) {
        #expect(AwsAmount.parse(text, locale: Locale(identifier: "de_DE")) == nil)
    }

    @Test func theAmountIsShownAsItIsStored() {
        #expect(AwsAmount.text(5) == "5" && AwsAmount.text(2.5) == "2.5" && AwsAmount.text(0) == "0" && AwsAmount.text(0.05) == "0.05")
    }

    // MARK: Words

    @Test func howOftenAlarmsAreChecked() {
        #expect(AwsWords.checked(roundSeconds: 120) == "Checked about every 2 minutes")
        #expect(AwsWords.checked(roundSeconds: 144) == "Checked about every 2 minutes")
        #expect(AwsWords.checked(roundSeconds: 360) == "Checked about every 6 minutes")
    }

    @Test func whatTheCostChecksCostComesFromCore() throws {
        let utc = TimeZone(identifier: "UTC")!
        let now = CoreJSON.parseDate("2026-12-25T12:00:00Z")!
        func line(_ next: String?) -> String {
            AwsWords.costs(perMonth: 0.6, next: next.flatMap(CoreJSON.parseDate), now: now, timeZone: utc)
        }
        #expect(line(nil) == "Once a day: about $0.60 a month.")
        #expect(line("2026-12-26T09:10:00Z") == "Once a day: about $0.60 a month. Next: tomorrow, 09:10")
        #expect(line("2026-12-25T21:05:00Z") == "Once a day: about $0.60 a month. Next: today, 21:05")
        #expect(line("2026-12-28T09:10:00Z") == "Once a day: about $0.60 a month. Next: 28 Dec, 09:10")
    }

    @Test func anAccountIsShownShort() {
        #expect(AwsWords.account("111111111111") == "1111…1111")
        #expect(AwsWords.account("1234") == "1234")
    }

    @Test func regionsAreTypedWithCommasOrSpaces() {
        #expect(AwsWords.regions(" eu-west-1, us-east-1  eu-west-1,") == ["eu-west-1", "us-east-1"])
        #expect(AwsWords.regions("") == [])
    }

    // MARK: The row for an expired login

    private func connector(_ state: ConnectorState, command: String? = nil) -> ConnectorStatus {
        ConnectorStatus(name: "aws", configured: state != .notSet, state: state, command: command)
    }

    @Test func oneRowForEachCommand() {
        let one = "aws sso login --profile staging", two = "aws sso login --profile 'other company'"
        let profiles = [profile("staging", "222222222222", on: true, command: one), profile("qa", "333333333333", on: true, command: one),
                        profile("other company", "111111111111", on: true, command: two), profile("off", "222222222222", on: false, command: "aws sso login --profile off")]
        let rows = AwsExpiredLogin.all(profiles: profiles, connector: connector(.connected), enabled: [.aws])
        #expect(rows.map(\.command) == [one, two])
        #expect(rows.first?.line == "Your AWS login has expired. Run \(one)")
        #expect(AwsExpiredLogin.all(profiles: profiles, connector: connector(.notSet), enabled: [.aws]).isEmpty)
        #expect(AwsExpiredLogin.all(profiles: profiles, connector: connector(.connected), enabled: [.jira]).isEmpty)
        // Before the profiles are read, the entry says it.
        #expect(AwsExpiredLogin.all(profiles: [], connector: connector(.refused, command: one), enabled: [.aws]).map(\.command) == [one])
        #expect(AwsExpiredLogin.all(profiles: profiles, connector: connector(.refused, command: one), enabled: [.aws]).count == 2)
    }

    // MARK: The card

    @Test func theCardHasNoTokenButtons() {
        #expect(ConnectorCard(.aws, connector(.notSet)).actions == [.connectNow])
        #expect(ConnectorCardAction.connectNow.title == "Connect")
        #expect(ConnectorCard(.aws, connector(.connected)).words == "Connected")
        #expect(ConnectorCard(.aws, connector(.connected)).actions == [.disconnect])
        #expect(ConnectorCard(.aws, connector(.refused)).actions == [.checkAgain, .disconnect])
        #expect(ConnectorCard(.aws, connector(.unreachable)).actions == [.checkAgain, .disconnect])
        #expect(ConnectorCard(.aws, connector(.unchecked)).actions == [.checkNow, .disconnect])
        #expect(ConnectorService.aws.title == "AWS" && ConnectorService.aws.fields.isEmpty)
    }

    // MARK: Items

    private func alarm() -> SourceItem {
        SourceItem(id: "a", source: .aws, externalId: "arn:aws:cloudwatch:eu-west-1:111111111111:alarm:orders-5xx-rate",
                   url: "https://eu-west-1.console.aws.amazon.com/cloudwatch/home", title: "orders-5xx-rate", body: "production · eu-west-1", status: "ALARM",
                   detail: ItemDetail(typeLabel: "Alarm"))
    }
    private func cost() -> SourceItem {
        SourceItem(id: "c", source: .aws, externalId: "cost/222222222222/abc-123", url: "https://console.aws.amazon.com/cost-management/home",
                   title: "Amazon EC2 costs more than usual", body: "", status: "cost")
    }

    @Test func anItemHasNoNumberAndTakesNoComment() {
        for item in [alarm(), cost()] {
            #expect(item.number == nil && !item.takesComments)
            #expect(item.numberedTitle(separator: " ") == item.title)
            #expect(ExternalLinks.link(for: item, jiraBaseUrl: "")?.label == "Open in AWS")
        }
        #expect(alarm().readableId == "Alarm" && cost().readableId == "Cost")
        #expect(ExternalLinks.safeURL("http://console.aws.amazon.com", source: .aws) == nil)
    }

    @Test func aBranchStartsWithTheKindAndNamesNoAccount() {
        #expect(BranchNaming.suggest(for: alarm()) == "alarm-orders-5xx-rate")
        #expect(BranchNaming.suggest(for: cost()) == "cost-amazon-ec2-costs-more-than-usual")
    }

    @Test func theTicketOfATemplateIsTheTitle() {
        let template = AgentTemplate(name: "t", branchPattern: "fix/{ticket}", firstPrompt: "Look at {ticket}")
        let fill = TemplateFill(template, item: cost())
        #expect(fill.message == "Look at Amazon EC2 costs more than usual")
        #expect(fill.branch == "fix/amazon-ec2-costs-more-than-usual")
    }
}
