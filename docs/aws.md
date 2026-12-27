# AWS alarms and unusual costs

With AWS connected, a CloudWatch alarm that carries your tag shows up in the Inbox while it fires. So does an unusual rise in costs that AWS Cost Anomaly Detection found. Start an agent on either, and it gets what AWS says about it and the name of the profile to use.

Switchyard reads AWS with your SSO profiles (IAM Identity Center), through the `aws` command. There is no token to paste and nothing to create in AWS apart from the tag.

**Read [What it costs](#what-it-costs) before you connect.** Cost checks are paid, and both kinds are switched on when you connect.

## Set it up

The names below are examples: the profile `production`, the account `111111111111`, the region `eu-west-1` and the alarm `orders-5xx-rate`.

1. **Install the AWS CLI, version 2**, on the computer where Switchyard runs.
2. **Make an SSO profile**, one for each account you want to watch, and sign in:

   ```sh
   aws configure sso --profile production
   aws sso login --profile production
   ```

   `aws configure sso` asks for your start URL, the account, what the CLI calls the role (your IAM Identity Center permission set), and a default region. A [read-only one](#limiting-what-an-agent-may-do) is a good choice. If you have SSO profiles already, you can use them as they are.
3. **Tag an alarm** that you want to see. See [Tag an alarm](#tag-an-alarm).
4. In Switchyard, open **Settings, Sources, AWS**:
   - Check which **Profiles** are on.
   - Check the **Regions**. Empty means the regions that your profiles name, or `us-east-1` if they name none.
   - Under **Alarms in the Inbox**, fill in **Tag**, for example `switchyard`. Leave **Value** empty to accept any value.
   - Under **Unusual costs in the Inbox**, choose the profiles under **Check with**.

   **Costs are on by default, and they are paid.** The first question is asked soon after you connect. If you do not want that, switch **Unusual costs in the Inbox** off before the next step. **Connect** saves what the card shows first.
5. Press **Connect**.

An alarm appears after it has been in `ALARM` for 2 minutes, at the next check. With a few profiles and regions, a check runs every 2 minutes. **Refresh** in the Inbox starts a check at once. It waits for the check at most 20 seconds, and what is found later appears by itself.

## Tag an alarm

Only alarms with your tag are shown. Capital and small letters count, in the key and in the value. Metric, composite and log alarms all work.

Tagging changes the alarm, so it needs a profile that may do that (`cloudwatch:TagResource`). Here it is called `production-admin`. Switchyard does not need it.

First, find the alarm's ARN:

```sh
aws cloudwatch describe-alarms --alarm-names orders-5xx-rate \
  --alarm-types MetricAlarm CompositeAlarm LogAlarm \
  --query '[MetricAlarms, CompositeAlarms, LogAlarms][].AlarmArn' --output text \
  --profile production-admin --region eu-west-1
```

Then tag it:

```sh
aws cloudwatch tag-resource \
  --resource-arn arn:aws:cloudwatch:eu-west-1:111111111111:alarm:orders-5xx-rate \
  --tags Key=switchyard,Value=orders \
  --profile production-admin --region eu-west-1
```

And check the tags:

```sh
aws cloudwatch list-tags-for-resource \
  --resource-arn arn:aws:cloudwatch:eu-west-1:111111111111:alarm:orders-5xx-rate \
  --profile production --region eu-west-1
```

If Terraform or another tool manages the alarm, set the tag there. Otherwise its next run may remove it.

Tag an alarm before it fires if you can. Switchyard remembers for an hour that a firing alarm has no tag, so a tag added while it fires can take that long to count.

## Profiles

Switchyard lists the profiles of `~/.aws/config` (or `AWS_CONFIG_FILE`, if Core has it) that have `sso_account_id` and either `sso_session` or `sso_start_url`. Profiles with a role (`role_arn`) or with keys are not listed. A profile that you add appears by itself.

Every profile is on at first. When two are for the same account, only one is on: the first in the file, until you choose another. The other says "Same account as NAME". So check that the one that is on is the one you want.

## Unusual costs

Switchyard does not look for anomalies itself. It lists those that AWS Cost Anomaly Detection found, so you need a cost monitor in AWS. See [AWS's guide](https://docs.aws.amazon.com/cost-management/latest/userguide/getting-started-ad.html). An account without a monitor finds nothing, and the card cannot tell that apart from "no unusual costs".

A management account can have monitors for all the accounts of your organization. If you have one with cost monitors, choose only that profile under **Check with**.

- **From** is the total impact in US dollars from which a cost is shown. It is $5 unless you change it. `0` shows everything. A new amount works on the costs that are already known, without a new question to AWS.
- Costs are asked about once a day for each account, for the last 7 days. **Refresh** does not ask, and neither does connecting again on the same day. If the computer's clock is wrong, one extra question is possible.
- A cost becomes unread again when its impact has doubled since you saw or dismissed it. It leaves the Inbox 7 days after its last change, once AWS no longer gives it and a later check has had a whole answer.

## What it costs

These are AWS's prices in US dollars, read on 25 December 2026. They are charged to your AWS account.

**Unusual costs are paid.** AWS charges $0.01 for [each request to Cost Explorer](https://aws.amazon.com/aws-cost-management/aws-cost-explorer/pricing/). Switchyard asks once a day for each profile under **Check with**: about **$0.30 a month for each profile**. The card shows the total. The first question goes out soon after you connect.

**Alarms are free only up to a limit.** CloudWatch gives each account [1,000,000 API requests a month free](https://aws.amazon.com/cloudwatch/pricing/). Above that it charges $0.01 for 1,000 requests. The pricing page does not name the two requests that Switchyard makes (`DescribeAlarms` and `ListTagsForResource`). It names three others as always charged, so these two count towards the free million.

Each check makes one request for each profile and region, and one more for each tagged alarm that is firing. For one profile, one region and 5 tagged alarms, at one check every 2 minutes over 30 days:

| | Requests a month | Cost while within the free million | Cost if the free million is already used up |
|---|---|---|---|
| No alarm fires | about 21,600 | $0 | about $0.22 |
| All 5 fire all month | about 129,600 | $0 | about $1.30 |

The free million is shared with everything else that calls CloudWatch in that account, such as monitoring tools. More requests come from **Refresh**, from long lists of firing alarms, and from a second computer with Switchyard, which asks the paid cost questions again as well. A firing alarm without your tag adds about 720 a month.

## What Switchyard may do

For this source it asks AWS four questions through `aws`, and no others:

| Permission the profile needs | What it is for |
|---|---|
| `sts:GetCallerIdentity` | Does the login work? AWS needs no permission for this. |
| `cloudwatch:DescribeAlarms` | Which alarms fire |
| `cloudwatch:ListTagsForResource` | Whether a firing alarm has your tag |
| `ce:GetAnomalies` | Unusual costs |

A policy that is enough for the Inbox:

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Effect": "Allow",
      "Action": ["cloudwatch:DescribeAlarms", "cloudwatch:ListTagsForResource", "ce:GetAnomalies"],
      "Resource": "*"
    }
  ]
}
```

Keep `"Resource": "*"`: with a narrower one, AWS does not answer composite alarms.

Switchyard changes nothing in AWS. For this source it assumes no role. It reads `~/.aws/config` and never writes it. It never runs `aws sso login` and opens no browser. Switchyard itself reads and stores no key or token. The `aws` command that it runs may renew your SSO login and writes its own caches (`~/.aws/sso/cache`, `~/.aws/cli/cache`); Switchyard writes nothing there. No text of an alarm or a cost goes to an AI before you start an agent.

## What an agent may do

**An agent can use every AWS profile with a live login on this computer.** A read-only profile guides it but does not lock it in.

An agent may do whatever the profile it uses can do. Its brief names a profile and says "Change nothing in AWS; propose a change to the code." That is a request, not a limit.

The brief names the profile of the alarm's account, or of the account that spent most. When there is no profile for that account, a cost's brief names the profile that was asked about costs, and says so. When no profile is on for it at all, the brief tells the agent to say so and stop. An agent on a remote host uses the profiles and logins of that host.

### Limiting what an agent may do

1. In IAM Identity Center, give yourself a permission set that can only read.
2. Make a profile with it (`aws configure sso --profile production-readonly`).
3. On the AWS card, switch that profile on for the account. The other one then goes off.

The four permissions above are enough for the Inbox but not for finding a cause. For that, an agent needs to read logs and metrics too. AWS's `ReadOnlyAccess` policy covers them, and also the four. It can read a lot of data as well, such as objects in S3, and what an agent reads goes to its AI provider.

**This limits the profile that the brief names, not the agent.** A read-only profile guides it but does not lock it in: an agent runs with your own configuration. To keep it from a profile that may change things, do not leave that profile signed in where agents run, or set its permissions in the configuration of Claude Code, Codex or OpenCode.

## When something does not work

| What you see | What to do |
|---|---|
| "No SSO profile found. Run `aws configure sso`." | Make a profile as above. A profile with a role or keys does not count. |
| "No SSO profile is on." | Switch a profile on. |
| "Switchyard needs the AWS CLI, version 2." | Install version 2, where Core finds it on its `PATH`. |
| "Your AWS login has expired. Run `aws sso login --profile production`" | Press **Copy command** and run it in a terminal. Then press **Check now** (or **Check again**) on the AWS card. Items stay in the Inbox meanwhile. |
| "The SSO login is expired." | The same, with the command shown. |
| "The permission NAME is missing." | Add that permission to the profile's permission set. `sso:GetRoleCredentials` means AWS no longer gives you this account with this profile. |
| "AWS could not be asked: …" | The rest of the sentence is what the `aws` command said. Try the same profile in a terminal. |
| "AWS did not answer the cost question. Switchyard asks again tomorrow." | Nothing. If it stays, check your network. |
| "Switchyard cannot read what it kept of AWS. Disconnect AWS and connect it again." | Press **Disconnect**, then **Connect**. |
| "AWS refused the cost question." | Check that Cost Explorer is enabled for the account. Switchyard asks again after 24 hours. |
| "AWS cannot be reached: it did not answer.", "AWS does not answer." or "AWS asked to slow down." | Check your network and wait. Items stay. A check stops asking a profile and region at the first silence or request to slow down, and tries again next time. |
| "Set a tag to see alarms." | Fill in **Tag**. |
| "Same account as NAME" | Nothing. To use this profile instead, switch it on. |
| "Core did not answer." | Press **Try again**. |

**An alarm is missing.** Check that it has been in `ALARM` for 2 minutes; that its tag matches, capital letters included; that its region is under **Regions**; and that the profile of its account is on.

**An alarm says "OK again".** It stopped firing or was deleted. It stays because an agent works on it. An alarm whose tag was removed stays too while an agent works on it, and still says "Alarm".

**Not supported.** The China and GovCloud regions, and endpoints of your own set in the AWS configuration or in `AWS_ENDPOINT_URL` variables, which Switchyard ignores.

**Going back to an older Switchyard.** Disconnect AWS first. Version 0.1.20 and earlier cannot read a list of sources with AWS in it.
