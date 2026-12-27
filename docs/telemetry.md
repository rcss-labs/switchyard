# Telemetry: sending figures to a collector of your own

Switchyard can send figures about its agents to a collector of yours, in the OpenTelemetry protocol (OTLP) over HTTP. It is off until you switch it on. Nothing is sent to us.

The collector and Grafana for it run on your computer, with one ready dashboard. This guide says what leaves, how to start the collector, what each message means, and how to stop it.

## What is sent, and what never is

With the switch on, Switchyard always sends:

- a random id of the installation, Switchyard's version and the name of the operating system;
- times, states, reasons for waiting, and model names;
- names of the built-in tools, and counts;
- tokens, and the estimated cost;
- limits of the plans.

Four more kinds of name are sent only when their own switch is on:

- names of agents;
- repositories, by the last part of their path (`none` for an agent without one);
- names of computers;
- names of tools and subagent types that are not built in. Without the switch such a tool is sent as `custom`. At most 200 different names are kept; the rest are sent as `other`.

Never sent, whatever the switches say:

- prompts, answers, texts of questions, plan steps, commands and arguments of tools;
- file names, paths, branch names, pull request titles and numbers, and ticket ids;
- environment variables, account names, your name or email;
- ids of agents and conversations.

Switchyard keeps the ids of conversations with their token counts in `telemetry.json` in its data folder, readable by you only; they never leave.

**What is no barrier.**

- Names off is not secrecy. Times, models and the number of agents tell much about a working day to whoever runs the collector.
- Switchyard cannot tell who is behind the address. A program running as you, an agent too, can change the setting, as it can change every other setting.
- The preview shows what Switchyard sends, not what Claude Code, Codex or OpenCode send themselves.
- The collector of `docs/telemetry/compose.yaml` listens on this computer only, and its Grafana lets whoever reaches it in as Admin, with no login.

## Start the collector

Run this in the folder of the repository:

```
docker compose -f docs/telemetry/compose.yaml up -d
```

It starts `grafana/otel-lgtm`, a collector, Prometheus and Grafana in one image, pinned to one version. The image is made for one computer, not for production.

Then open Grafana at http://localhost:3000. It asks for no login: whoever reaches the port is Admin. That is why it listens on this computer only. Do not change the ports to listen on the network.

The first start downloads the image, and on the first run Grafana downloads its plugins too. In the trial that run received about 96 MB.

The ports are 4318 for the collector and 3000 for Grafana. If another program uses one of them, set another in the same command, for example `SWITCHYARD_OTLP_PORT=4319 SWITCHYARD_GRAFANA_PORT=3100 docker compose -f docs/telemetry/compose.yaml up -d`. Then the address in Switchyard is `http://localhost:4319`, and Grafana is at `http://localhost:3100`.

The dashboard is called "Switchyard agents". It is put into Grafana by the compose file, so there is nothing to import.

## Switch it on

In Settings, open **Telemetry**. Set the address to `http://localhost:4318` (or your other port), and switch telemetry on.

The address must be `https`, or `http` to this computer: `localhost` or a loopback address (`127.0.0.1`, `[::1]`). It may not hold a user name, a password, `?`, `#`, spaces or a backslash. It may have a path before `/v1`. Another address is refused with "Use https, or http to this computer.", and nothing is saved. Switchyard keeps an address that is already saved while the switch is off, so that you can always switch telemetry off. A save that switches telemetry off still goes through, with the address that was saved before.

**Names.** There are four switches, all off:

- **Names of agents**, sent as `agent_name`;
- **Repositories**, sent as `repository`;
- **Computers**, sent as `host`;
- **Custom tools and subagent types**.

Without them a computer is sent as `local` or `host`. Tokens and cost never carry a name: they are by tool and model only.

**Test and the preview.** **Test** and **Show what would be sent** use the saved settings, not what is on the screen. Save first, then test or preview. **Test** sends one request without data to the saved address, also while the switch is off. **Show what would be sent** builds the next request from the agents of now and shows it as text. Nothing is sent.

## The tools' own telemetry

Claude Code and Codex can send telemetry themselves. When they do, Switchyard leaves out the figures they already send, so that nothing is counted twice. Switchyard does not check OpenCode, so for OpenCode agents it leaves out nothing.

- **Claude Code** sends its own when `CLAUDE_CODE_ENABLE_TELEMETRY=1` and an exporter is named in `OTEL_METRICS_EXPORTER` or `OTEL_LOGS_EXPORTER`. With a metrics exporter, Switchyard leaves out tokens and cost. With a logs exporter, it leaves out tool calls and subagents.
- **Codex** sends its own when `[otel] exporter` in its config is not `none`. Switchyard then leaves out tokens and tool calls. Cost stays, because Codex sends none.

Time, waits, turns, limits and failures are always sent. The tools do not send them.

Switchyard reads only these keys: the `env` of `~/.claude/settings.json` and its own environment for Claude Code, and `~/.codex/config.toml` for Codex. It does not look at managed settings, at what a shell profile sets in a terminal, or at a host. On a host the page says that Switchyard could not look.

For each tool you can overrule what Switchyard found:

- **By itself** (the default): Switchyard's finding decides;
- **Send anyway**: nothing is left out;
- **Leave out**: what the tool could send is left out.

## The command line

```
yard telemetry status
yard telemetry status --json
yard telemetry preview
yard telemetry test
```

- `status` prints the state, the problem if there is one, the last send, the next try, and what each tool sends itself.
- `preview` prints the request the next send would have. Nothing is sent.
- `test` sends one request without data and prints what the collector answered. It exits with 1 when the collector did not take it, and with 2 when this Switchyard has no telemetry.

## When something goes wrong

The page shows one line when there is a problem. Each line means:

| What you see | What it means | What to do |
|---|---|---|
| The collector does not answer. The figures are kept; next try 14:06. | The collector gave no answer, or it answered 408, 502, 503 or 504. The figures are kept and Switchyard tries again. | Check that the collector runs (`docker compose -f docs/telemetry/compose.yaml ps`) and that the address has the right port. Nothing else is needed: the next try sends what was counted meanwhile. |
| The collector asks to slow down. Next try 14:20. | The collector answered 429. | Nothing. Switchyard waits as long as the collector asks, at most 10 minutes, and goes on. |
| This collector asks for a login, and Switchyard has none to give yet. Use a collector on this computer. | The collector answered 401 or 403. | Use a collector on this computer, such as the one of `docs/telemetry/compose.yaml`. |
| This address takes no OTLP. It should end before `/v1/…`. | The collector answered 404: the address has a path that the collector does not know. | Set the address to the host and port only, for example `http://localhost:4318`. |
| The collector did not accept the data: TEXT. | The collector refused the request (400, 415 or another answer). TEXT is the collector's own words, cut to 200 characters. | Read TEXT. It names the problem. If it does not make sense to you, tell whoever maintains Switchyard, with the text. |
| The collector dropped 3 of 212 figures: TEXT. | The collector took the request but did not store 3 of its figures. TEXT says why, if it says. | Read TEXT. The dropped figures are not sent again. |
| Use https, or http to this computer. | The address is not allowed. It was not saved. | Change the address to one of the allowed forms above. |
| There are too many figures to send: more than 1 MB. | The request is larger than 1 MB, even without names. Nothing is sent. | There is no setting for the size. The figures stay in Switchyard. If it does not go away, tell whoever maintains Switchyard. |
| Switchyard could not put the figures together. | Switchyard could not build the request from its figures. Nothing is sent. | Switchyard tries again by itself. If it stays, tell whoever maintains Switchyard. |
| Switchyard could not read its own figures. | Switchyard could not read the figures it keeps. Nothing is sent. | Switchyard tries again by itself. If it stays, tell whoever maintains Switchyard. |
| Switchyard cannot save telemetry.json; after a restart tokens could be counted wrongly. | Switchyard could not write the file that remembers what was counted. | Check that the disk has free space and that Switchyard's data folder is writable by you. |

TEXT is shown as plain text. The problem and the answer are kept until the next send.

**A 200 means the collector took the request. It does not mean Prometheus stored it.** A figure that is too old, or too far ahead, can be refused by Prometheus while the collector still answers 200. The whole batch can be refused that way. If the dashboard stays empty while the answer is 200, look at the clock of this computer first: a clock that is far off gives an empty dashboard.

## How the figures count

- **Tokens and cost count from the moment of switching on**, not from before. Times, turns and tool calls are counted in memory since Switchyard started, also while the switch is off, so the first send holds what they add up to since then.
- **A new agent's first value counts.** This needs the collector's flag `created-timestamp-zero-ingestion`, which `compose.yaml` sets. A collector of your own without it loses the first value of each series in `increase()`.
- **Totals never go down while Switchyard runs.** After a restart of Switchyard the totals begin again with a new start time, and a dashboard reads them with `increase()`.
- **Two agents with the same name in one repository share a series** when names are on, and the same computer. Their figures add up in one series. When one of them is removed, its figures are counted again. Switchyard cannot tell them apart without their ids, and the ids never leave.
- **A state that no agent is in is sent as 0**, so that a gauge does not stay at its last value.
- **Switching a Names switch, or setting a tool to "Send anyway", starts new series.** `increase()` counts their totals since Switchyard started once more.

## A service on the internet

Switchyard sends to one address, with no header and no key. So it cannot send a secret to a service on the internet, and there is nothing to set for one. Reach such a service through a collector of your own: Switchyard sends to that collector, and the collector adds the credentials and sends on. The address in Switchyard is then the collector's, which must be `https`, or this computer.

## Stop and remove

To stop the collector and remove its containers:

```
docker compose -f docs/telemetry/compose.yaml down
```

The stored figures stay in the volume `data`, and the next `up -d` has them again.

To remove the data too, add `-v`:

```
docker compose -f docs/telemetry/compose.yaml down -v
```

**`down -v` deletes the data.** Every figure the collector has stored is gone, and it cannot be brought back. The downloaded plugins go too, so the next start downloads them again.

Switching telemetry off in Switchyard stops the sending. It does not stop or remove the collector.

## The dashboard

![The Switchyard agents dashboard in Grafana](telemetry/dashboard.png)

The figures in this picture are made up.
