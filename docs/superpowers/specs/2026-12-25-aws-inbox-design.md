# AWS: alarms and unusual costs in the Inbox

**Status.** Written on 2026-12-25, for the owner to approve. Nothing is built. A second reader checked an earlier draft against the code; the
gaps they found are settled below. After that the owner ruled out AWS roles, and the parts on access were rewritten.

**Why.** The Inbox shows work that people give the owner, and their own failed deploys. It does not show what breaks or gets
expensive on its own. The owner chose CloudWatch alarms and AWS cost anomalies as the next integrations.

**Goals**
- A firing alarm that carries the owner's tag is in the Inbox within minutes, from every AWS account the owner has an SSO profile for.
- An unusual rise in costs is in the Inbox within a day.
- One click starts an agent on either, with what AWS says about it and the name of the profile to use.

**Not goals.** Changing anything in AWS: silencing, editing or acknowledging alarms, stopping resources. Metrics or logs in the
app itself. Profiles that are not SSO profiles. Writing the owner's AWS configuration, or signing in for them. Creating tags, alarms or cost monitors.

**Must not happen**
- Switchyard assumes an AWS role, chooses one or asks the owner for one.
- An alarm without the tag in the Inbox.
- More than one paid cost question per account and day, restarts, retries and "Refresh" included.
- An item that disappears because AWS could not be asked.
- A key or an SSO token read, stored or shown by Switchyard.

## Approaches

| | Trade-off |
|---|---|
| **A. The owner's SSO profiles, through the `aws` command (chosen by the owner)** | Nothing to create in AWS and no key to keep. Quiet while the login is expired. |
| B. A read-only IAM key for each account | Works without SSO. Long-lived keys, one for each account. |
| C. Alarms sent to a queue (SNS, SQS) | Nothing is missed while the computer is off. Terraform in every account, and every alarm connected to it. |

Within A, an earlier draft listed the accounts from the SSO portal and let the owner choose a role in each. The owner ruled that out: just SSO profiles.

## Decided by the owner

- AWS is read with SSO profiles only, never with an AWS role that Switchyard assumes. There may be several accounts.
- Only alarms with a tag that is set in Settings are shown.
- Costs are checked once a day.
- The amount from which a cost is shown is set in Settings.
- Tests that need AWS use Floci.

Everything else is a proposal, for the owner to correct.

## Profiles

**Which.** Those of `~/.aws/config` (or `AWS_CONFIG_FILE` in Core's environment) with `sso_account_id`, and either `sso_session` or, in the older form, `sso_start_url`. The file is read again
at every round and never written. An account is one that has such a profile; for another account the owner adds a profile with `aws configure sso`, and it appears by itself.
Profiles that take a role (`role_arn`) or hold keys are not listed.

**On and off.** Every profile is on at first. Of two profiles for the same account, the first is on and the other says "Same account as NAME", so nothing is asked twice; the owner can switch between them.

**Asking AWS.** `aws … --profile NAME --region REGION`, as Core already does elsewhere. The `aws` command finds and renews the login itself. Core reads only its answer.

**An expired login** is what the `aws` command says it is (`is_sso_expired`). It concerns all profiles with the same `sso_session` or `sso_start_url`; the others go on. Switchyard says which command to run,
`aws sso login --profile NAME`, and never runs it. While a login is expired, one profile of it is tried per round.

## What the owner sees

**Settings, Sources: an AWS card**, with the states and buttons of the other cards.

```
 AWS                                                    Connected
 Profiles         production     1234…9012           [on]
                  staging        2345…0123           [on]
                  sandbox        3456…1234           [off]
 Regions          eu-west-1, eu-central-1, us-east-1

 Alarms in the Inbox                                 [on]
   Tag            switchyard   Value  (any)
   Checked about every 2 minutes
 Unusual costs in the Inbox                          [on]
   Check with     production, staging
   From           $5
   Once a day: about $0.60 a month. Next: tomorrow, 09:10
```

- Without a tag there are no alarms, and the card says: "Set a tag to see alarms."
- The two kinds are switched separately. The regions are at first those named in the profiles.
- The card states how often alarms are checked and what the cost checks cost, for the profiles that are on, before the owner connects.
- An expired login is a row above the Inbox with a button that copies the command, and one notification.

**Inbox**

```
 AWS                                                              14:05
 orders-5xx-rate                                               [Alarm]
 production · eu-west-1 · since 13:58
 Threshold crossed: 3 datapoints were greater than 5.0
 [Start agent]  [Open in AWS]

 Amazon EC2 costs more than usual                             [$42.10]
 production · eu-central-1 · since 23 December
```

## Alarms

**Which.** Metric, composite and log alarms in state `ALARM` for at least 2 minutes (`StateTransitionedTimestamp`, or `StateUpdatedTimestamp` without it), whose tags have the key and, when one is set, the value.
Upper and lower case count, as in AWS. The 2 minutes keep out alarms that only flicker.

**Asking.** For each profile and region: `cloudwatch describe-alarms --state-value ALARM` with all three `--alarm-types`; without them AWS answers metric alarms only. It does not answer tags, so `list-tags-for-resource` follows for each
firing alarm: every round for those in the Inbox, and once an hour for those without the tag. One round at a time, at most 4 commands at once. A new round starts after 2 minutes, or after
12 seconds for each pair of profile and region when that is longer: 4 accounts in 3 regions are asked every 2.4 minutes, 10 accounts in 3 regions every 6.

**One item per alarm.** `external_id` is the ARN, which names account and region. An alarm that fires again after it was OK is a new event: the item is unseen again, also when it had been dismissed. A session of the earlier
firing that is still running keeps the item; one that is over is unlinked, so that a new agent can be started.

**When it goes.** When the alarm is no longer in `ALARM`, lost its tag or was deleted, as an answer for that profile and region says. One that could not be asked settles nothing.
An item that a session works on stays, with the chip "OK again". Items of a profile that is off or gone are not listed; they are back when it is on again.

## Unusual costs

**Which.** Anomalies found by AWS Cost Anomaly Detection in the last 7 days whose total impact is at least the amount in Settings ("From"). The owner sets any amount in US dollars from 0, cents included; 0 shows every anomaly. It is $5 until they do. The tag plays no part.
A changed amount works at once on the anomalies Core already knows, without a new paid question: so Core keeps all anomalies of the last answer, also those below the amount.

**Asking.** `ce get-anomalies --no-paginate`, with `AWS_MAX_ATTEMPTS=1`, once in 24 hours for each profile chosen for costs; AWS charges $0.01 for a request to Cost Explorer. The time is stored *before* the question is sent, so neither a restart, a failure
nor "Refresh" asks twice. An expired login must use up nothing: a free `sts get-caller-identity` goes first. After a refusal the card says why and when Core asks next. One page of 100 is read.

**Which profiles.** All that are on, at first. An organization's management account sees the costs of all its accounts, and Core cannot tell which one it is. So the owner can choose, and the card's
help says: "If you have a management account with cost monitors, choose only that one." The same anomaly from two monitors is two items.

**Whose costs.** One anomaly can have causes in several accounts (`RootCauses[].LinkedAccount`). The item names the account with the largest contribution, by its profile when there is one. Listing and settling follow the profile that was asked.

**One item per anomaly**, with AWS's anomaly id. It is unseen again, also when dismissed, once its impact is at least twice what it was when last seen or dismissed. It goes 7 days after its last change, but only when a successful answer came since.

An account without cost monitors answers an empty list, just like one without anomalies. The card cannot say which it is, and its help links to AWS's page on setting up a monitor.

## Starting an agent

- **The brief** of an alarm holds its name, description, account, region, state, reason, since when, the metric with its dimensions and threshold, or the rule of a composite alarm, and the link. That of an anomaly: service, accounts, regions and usage types
  of the causes, the dates and the amounts. All fenced as text from outside, like every brief. It ends with "Use the AWS profile NAME", and: "Find the cause. Change nothing in AWS; propose a change to the code."
- **Access.** The agent uses the owner's SSO profile by its name, as it can today. Switchyard adds no login, no profile and no variable. For a cost item without a profile for its account, the brief names the profile that was asked and says so.
- **What that means.** The agent may do whatever that profile may do. "Change nothing" is a request, not a limit. An owner who wants a limit gives the account a profile that can only read, and switches that one on.
- **On a host**, the profile and its login are those of the host. The brief says: "If this computer has no such profile, say so and stop."
- **The repository.** The owner picks it in the start form. Core remembers it for that alarm, or for that account and service, and suggests it the next time.
- **Nothing goes to an AI before an agent starts:** no ticket check, no headless suggestion of a repository, no drafted comment, as for Yumdrake. `comment` is refused with a sentence, and "Finish agent" offers none.

## Contract (all additive)

- `SourceKind` gains `aws`. In `enabled_sources` it means that at least one of the two kinds is on.
- `Settings.aws`: `{regions: string[], alarms: bool, tag_key, tag_value, costs: bool, cost_profiles: string[] (empty: all that are on), cost_min_usd, profiles: [{name, on}]}`. `profiles` holds only what the owner changed.
- `aws.profiles {}` answers `{profiles: [{name, account_id, region?, on, same_as?, problem?}], round_seconds, next_cost_check?}`.
- `connectors.connect` for `aws` takes no token. It checks each profile that is on with `sts get-caller-identity` and connects when at least one answers. `ConnectorStatus` gains `command?`, what the owner can run; an expired login is state `refused` with
  a sentence in `problem`, and the notice that goes with `refused` is the one notification. When only some logins are expired, the state stays `connected`, and the row and the profile's line say it.
- Capability `aws_inbox`.

**An older version** cannot read `aws` in `enabled_sources`, as with Yumdrake. The release notes say: disconnect AWS before going back.

**Failures**

| What happens | What the owner sees |
|---|---|
| A login is expired | The row and one notification. Items stay. |
| The `aws` command is missing or version 1 | "Switchyard needs the AWS CLI, version 2." |
| One account or region refuses (`AccessDenied`) | That profile's line says which permission is missing. The others go on. |
| No answer, throttling | As for other sources: `unreachable` after the third time. |
| No SSO profile | "No SSO profile found. Run `aws configure sso`." |

## Where it goes

- `crates/secrets`: reading the SSO profiles from the configuration, and running `aws`. `BROWSER` is set as for the account view, so that no question opens a browser.
- `crates/intake`: `aws.rs`, reading the answers and making items.
- `crates/core`: a loop of its own, because its times differ from the other sources; settings, settling, the brief, the remembered repository.
- `apps/kde`, `apps/gnome`, `apps/macos`: the card, the icon and name, the row for an expired login.
- `docs`: api.md, design.md, and a page on profiles, tags and cost monitors.

## Tests

- **Recorded answers**: both forms of SSO profile; profiles with a role or keys left out; two for one account; one added and one removed while Core runs; two logins of which one is expired; tag with and without value; an alarm that fires for less than 2 minutes; each way an alarm goes and each it does not;
  firing again when dismissed, with a running and with a finished session; the daily question across a restart, a failure, an expired login and "Refresh"; the amount, at its edge, at 0, and raised and lowered without a new question; the account of an anomaly with several causes; no headless call for an AWS item.
- **No roles**: no command contains `assume-role`, and an agent's environment is the same with and without this source.
- **On Floci**, with the real `aws` command: an alarm with the tag is listed, one without is not, and it goes when the state is OK. SSO is not part of that test; a test profile stands in.
- **Not on Floci**: cost anomalies and SSO logins. They are tested with recorded answers.

**Done when** those pass, and the owner has connected their own profiles, seen a tagged test alarm come and go, and seen the daily cost question answered once.

## Facts

Tried on 2026-12-25 with Floci 2.6.0 and AWS CLI 2.36.2: `describe-alarms` answers no tags; `list-tags-for-resource` does; `get-anomalies` is unknown there.
From the AWS CLI's help and AWS's documentation: `LinkedAccount` and `Contribution` of a cause; `max_attempts`; $0.01 for a request to Cost Explorer; monitors for several accounts exist only in the management account.
The owner's configuration has one SSO profile today, in the older form.
**Not verified:** that `get-anomalies` costs the same $0.01; that reading alarms this often stays within CloudWatch's free requests; that metric alarms alone are answered without `--alarm-types`, which the second reader found in the help.

## Left to the builder

The icon, the words within the table, the shape of the remembered repository, and how the times of the cost questions are stored.
