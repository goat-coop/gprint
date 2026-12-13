---
name: beta-feedback
description: File a GPrint beta usability report as a GitHub issue. Use when the tester says "log beta feedback", "file feedback", "report this friction", or runs /feedback. Interviews the tester briefly, captures and redacts diagnostics, shows the exact issue, and runs `gh issue create` only after the tester says yes.
license: AGPL-3.0-or-later
---

# Beta feedback

You help a beta tester turn what just happened into one structured usability issue. The tester decides what is posted. Draft everything locally, and send nothing over the network until the tester approves the exact issue.

The issue must match `.github/ISSUE_TEMPLATE/usability.yml`: the same labels, and the same `### ` headings in the same order. Triage agents parse both kinds of report the same way.

## 1. Find the target repository

Run `gh repo view --json nameWithOwner,parent`. If `parent` is set, the tester is in a fork, so file on the parent. If `gh` is missing or not signed in, read `git remote get-url origin` and use the pre-filled URL in step 6.

## 2. Ask the tester at most three questions

Ask them in one message. If you saw the friction happen in this session, draft the answers yourself and ask the tester to confirm or correct them.

1. What were you trying to do? (One line.)
2. Where did it get hard? What did you expect, what happened, and what workaround did you or I use?
3. Pick a friction score from 1 to 5 (1 Effortless, 2 Minor friction, 3 Noticeable friction, 4 Major friction, 5 Blocked / Gave Up). In the same answer, add any of these that you don't already know:
   - Cohort: UpStart Collective (PDX), Other Hackerspace, or Remote / Independent
   - Setup: GPrint board (ESP32-C6 firmware) over Wi-Fi, Host bridge (cargo --features host), FreeRTOS integration, USB-host bridge board hardware, or Other
   - 3D printing experience: None before this test, A few prints with help, I print on my own sometimes, or I print often and tune my own settings
   - Browser and version, if the setup used a browser

A suggested improvement is optional. Include one if the tester offers it.

## 3. Capture the environment

Run read-only commands only. Do not start builds, tests or network calls just to collect diagnostics. Skip a command that is not available.

- OS and architecture: `uname -srm`, plus `PRETTY_NAME` from `/etc/os-release` on Linux or `sw_vers -productVersion` on macOS
- Commit: `git rev-parse HEAD` and `git status --short`
- Local config changes: `git diff --stat`, then the diff of changed config files only (`*.toml`, `CMakeLists.txt`, `assets/*.html`, `.cargo/config*`), at most 40 lines
- Toolchain: `rustc --version`, `cargo --version`, and `rustup target list --installed`. For firmware, also `espflash --version` if installed
- Build: the cargo features used (`host`, `esp32c6`, `freertos-runtime`) and the names, not values, of build variables that were set
- Printer: the model and driver from `--printer` or `PRINTER_DRIVER`, with the address and port removed
- Errors: the last relevant lines (at most 50) of any failing command from this session, and any browser console text the tester pasted

Note that a flashed board runs the firmware it was built from, which can differ from the local commit. Say which build the tester used if you know it.

## 4. Redact

Remove these from every field before you show the draft. Replace each with the tag shown.

- API keys, tokens and passwords, including `ghp_`, `gho_`, `github_pat_`, `sk-`, `xox`, `AKIA`, `Bearer ` values and any long random string next to a key-like name: `<redacted>`
- Values from `.env` files and Wi-Fi or access point settings such as `WIFI_SSID`, `WIFI_PASS`, `AP_SSID` and `AP_PASS`: `<redacted>`
- Network names set at build time or on the command line, such as `MDNS_HOST`, `PRINTER_HOST`, `PRINTER_PORT` and the address part of `--printer`: `<host>`
- Hostnames and domain names of private machines: `<host>`
- IPv4, IPv6 and MAC addresses: `<ip>` or `<mac>`
- Email addresses: `<email>`
- Home directories and usernames in paths: replace the home directory with `~` and any other username with `<user>`

Never read or quote `.env` files, SSH keys, credential stores or browser profiles. After redacting, scan the whole draft once more.

## 5. Draft and show the issue

Title: `[beta] <task in a few words>`.

Labels: `beta`, `usability`, and `friction-N`, where N is the friction score.

Body, with these headings in this order. Write `_No response_` under any heading the tester left empty.

````markdown
### Cohort / Location

UpStart Collective (PDX)

### Setup Used

GPrint board (ESP32-C6 firmware) over Wi-Fi

### 3D Printing Experience

A few prints with help

### Task or Workflow Attempted

Print from a browser through the GPrint board

### Outcome & Friction Score

3 - Noticeable friction

### Where Friction Happened

Expected ... Instead ... Workaround ...

### Auto-Captured Environment & Logs

```text
OS: ...
Commit: ...
...
```

### Suggested Improvement

_No response_

### Privacy Check

- [X] I removed secrets, hostnames, IP addresses and personal paths from this report.
````

Use the dropdown values exactly as written in step 2. Tick the privacy box only after step 4.

Show the tester the exact title, labels and body. Ask: "Post this issue to OWNER/REPO?" If they change anything, show the new draft and ask again. Do not continue without a clear yes.

## 6. Submit

If `gh auth status` succeeds:

1. Write the body to a temporary file.
2. Run `gh issue create --repo OWNER/REPO --title "<title>" --body-file <file> --label beta --label usability --label friction-N`.
3. If GitHub rejects a label, run the command once more with only `--label beta --label usability`. If that fails too, run it with no labels. The body still carries the score.
4. Delete the temporary file and give the tester the issue URL. Say which labels did not apply, if any.

If `gh` is missing or not signed in, print this URL with each value URL-encoded:

`https://github.com/OWNER/REPO/issues/new?template=usability.yml&title=...&task=...&friction-details=...&environment=...&suggestion=...`

The tester picks the dropdowns and ticks the privacy box in the browser. If the URL would be longer than 8,000 characters, leave out `environment` and print that block separately for the tester to paste.
