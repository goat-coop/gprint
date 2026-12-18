---
name: beta-feedback
description: File a GSlicer and GPrint beta usability report as a GitHub issue. Use when the tester says "log beta feedback", "file feedback", "report this friction", or runs /feedback. Interviews the tester briefly, captures and redacts diagnostics, shows the exact issue, and runs `gh issue create` only after the tester says yes.
license: AGPL-3.0-or-later
---

# Beta feedback

You help a beta tester turn what just happened into one structured usability issue. Testers use GSlicer and GPrint together and install nothing: they sign in to the GSlicer site with GitHub, add the space's printers with an invite link or its QR code, and print from a browser, from anywhere. The report is about how easily they worked out how to print. The tester decides what is posted. Draft everything locally, and send nothing over the network until the tester approves the exact issue.

The issue must match `.github/ISSUE_TEMPLATE/usability.yml`: the same labels, and the same `### ` headings in the same order. Triage agents parse both kinds of report the same way.

## 1. Find the target repository

Run `gh repo view --json nameWithOwner,parent`. If `parent` is set, the tester is in a fork, so file on the parent. If `gh` is missing or not signed in, read `git remote get-url origin` and use the pre-filled URL in step 6.

## 2. Ask the tester

Ask two open questions and one list of quick picks, all in one message. If you saw the friction happen in this session, draft the answers yourself and ask the tester to confirm or correct them.

1. What were you trying to do? (One line.)
2. Where did it get hard? What did you expect, what happened, and what workaround did you or I use?
3. Answer these quick picks. Skip any you already told me.
   - Friction score: 1 Effortless, 2 Minor friction, 3 Noticeable friction, 4 Major friction, 5 Blocked / Gave Up
   - Cohort: UpStart Collective (PDX), Other Hackerspace, or Remote / Independent
   - Device you printed from: Phone, Tablet, Laptop or desktop, or Other
   - Browser: Chrome, Safari, Firefox, Edge, or Other
   - 3D printing experience: None before this test, A few prints with help, I print on my own sometimes, or I print often and tune my own settings
   - Did your print come out right the first time? Yes, it came out right the first time; It came out right after I changed something; It took several tries; I never got a good print; or I didn't get as far as printing
   - What did you change? Any of: Nothing, I printed it as it came; Changed slicer settings; Used or edited a Python plugin (Plugins tab); Edited the model; Something else
   - Were you able to print without supports? Yes, it printed fine without supports; No, it needed supports; I didn't try without supports; or Not sure
   - Were the default settings good? Yes, I didn't change anything; Mostly, I changed a few; No, I changed a lot; or Not sure
   - GSlicer's Plugins tab runs short Python scripts that can build a model from plain text, and you don't need to be a programmer: you can describe the shape to an AI assistant and let it write the plugin (some people call this vibe coding). Would you want to make models this way? Yes, I'd like to try; Maybe, if there were examples to start from; Not right now; or I already do this
   - Plugins can also change how a print's surface looks, such as fuzzy skin, hair-like strands or repeating patterns (the starter Fuzzy Waves plugin is one example), and again an AI assistant can write the plugin from your description. Would you want to try this? Same four answers.

A suggested improvement is optional. Include one if the tester offers it.

## 3. Capture the environment

The tester may have printed from a phone while you run on a laptop, so ask instead of guessing when the device is not this machine. Run read-only commands only, and skip any that are not available. Do not start builds, tests or network calls to collect diagnostics.

- Device: what the tester printed from, its operating system, and the browser and version
- This machine, only if the tester printed from it: `uname -srm`, plus `PRETTY_NAME` from `/etc/os-release` on Linux or `sw_vers -productVersion` on macOS
- Printer: the printer's name as the GSlicer site showed it
- Errors: the exact text of any error message the tester saw, and any browser console text they pasted, at most 50 lines
- When: the date and rough time of the attempt

## 4. Redact

Remove these from every field before you show the draft. Replace each with the tag shown.

- API keys, tokens and passwords, including `ghp_`, `gho_`, `github_pat_`, `sk-`, `xox`, `AKIA`, `Bearer ` values and any long random string next to a key-like name: `<redacted>`
- Invite links and codes, QR code links, sign-in links and Wi-Fi passwords: `<redacted>`
- Hostnames and domain names of private machines: `<host>`
- IPv4, IPv6 and MAC addresses: `<ip>` or `<mac>`
- Email addresses: `<email>`
- Home directories and usernames in paths: replace the home directory with `~` and any other username with `<user>`

Never read or quote `.env` files, SSH keys, credential stores, browser profiles or saved passwords. After redacting, scan the whole draft once more.

## 5. Draft and show the issue

Title: `[beta] <task in a few words>`.

Labels: `beta`, `usability`, and `friction-N`, where N is the friction score.

Body, with these headings in this order. Write `_No response_` under any heading the tester left empty.

````markdown
### Cohort / Location

UpStart Collective (PDX)

### Device Used

Phone

### Browser Used

Chrome

### 3D Printing Experience

A few prints with help

### Task or Workflow Attempted

Sign in with GitHub, add the printer with the invite link, and print a Benchy on the Dreamer

### Outcome & Friction Score

3 - Noticeable friction

### Where Friction Happened

Expected ... Instead ... Workaround ...

### First Print Result

It came out right after I changed something

### Changes You Made

Changed slicer settings

### Printing Without Supports

Yes, it printed fine without supports

### Default Settings

Mostly, I changed a few

### Interest in Making Models with Scripts

Maybe, if there were examples to start from

### Interest in Scripts for Surface Effects

Yes, I'd like to try

### Auto-Captured Environment & Logs

```text
Device: phone, Android 15
Browser: Chrome 131
Printer: Dreamer
Error: ...
```

### Suggested Improvement

_No response_

### Privacy Check

- [X] I removed passwords, invite links and codes, IP addresses and personal paths from this report.
````

For more than one change, join the answers with a comma and a space, as GitHub does.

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

The dropdowns cannot be pre-filled, so tell the tester which answers to pick for them.

The tester ticks the privacy box in the browser. If the URL would be longer than 8,000 characters, leave out `environment` and print that block separately for the tester to paste.
