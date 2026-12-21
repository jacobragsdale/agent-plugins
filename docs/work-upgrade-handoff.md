# Handoff: move an existing deployment to 3.0

You are an agent in the company's private copy of this repository. People there still use the old desktop app
(versions 0.2 to 2.x, built with Tauri). Your job is to work out and prepare the smoothest way to move them to the 3.0
helper and server. You can see facts that whoever wrote this could not, so treat the route below as a suggestion and
change it where the facts disagree.

**Goal:** everyone moves with as little effort as possible, ideally one download and one click, and never has to
download anything by hand again. Overwriting people's installed skills is acceptable as long as reinstalling them is
easy. Losing published packages is not.

**This repository is public.** Write company names, hosts, user counts and findings in the private copy only, and never
push them here.

## Stop and ask the owner first

Investigate, build and rehearse freely. Ask before you:

- touch the live server, its database, its archive store, or anything it serves;
- raise a version number that makes the old app prompt people;
- change anything on someone's computer, or send anything to users;
- create, move or use the update key or a signing certificate.

## Find out first

All of this is read-only. Write the answers in the private copy.

1. **Which version do people have?** Look at `minimumClientVersion` and `latestClientVersion` in the live
   `/api/health`, at client versions in the server's data, and at the last published installer.
2. **What does the old app do when an update exists?** No version in this repository updates itself: it links to a
   download page. The company copy may differ:
   `git grep -n -i -E "updater|certificateThumbprint|signCommand|signtool"`.
3. **How does the company copy differ from this repository?** Compare it with the commit it started from. List every
   filled-in `PORT:` value, and every change that has to survive.
4. **How is the old app signed?** On a computer that has it:
   `Get-AuthenticodeSignature "$env:LOCALAPPDATA\Agent Plugins\*.exe"`. Find out who holds the certificate, whether
   computers trust it, and whether Defender or SmartScreen has ever stopped an installer.
   Then check whether Defender blocks programs it has not seen widely:
   `Get-MpPreference | Select-Object -Expand AttackSurfaceReductionRules_Ids` next to `..._Actions`, for the rule
   `01443614-cd74-433a-b99e-2ecdc07bfc25`. Action 1 means it blocks. Every new helper is such a program, so updates would
   be refused (the old helper stays) until IT trusts the signing certificate or excludes
   `%LOCALAPPDATA%\agent-plugins\bin`.
5. **Which installer was used?** The per-user one (NSIS), the all-users one, or the MSI. See the table below.
6. **How is the server deployed, and how is a deployment undone?** Also where PostgreSQL is backed up, and whether a
   restore has ever been tried.
7. **Where are the package archives?** Usually Artifact Keeper. How many packages and versions, and are there any MCP
   servers?
8. **Which agents do people use, and do they share computers?** Setup and sync are per Windows user.

## What is already known

"Tested" means it ran, outside the company network. "Read" means someone read the code and nobody tried it.

| Fact | How sure |
| --- | --- |
| On refresh the old app reads `/api/health`. Below `minimumClientVersion` it says it is too old and offers **Update Agent Plugins**. Below `latestClientVersion` it shows a link that a new version is available. Both open `<marketplace>/#download`, unless the `DownloadUrl` policy says otherwise. | Read |
| The new portal sends `/#download` to **My setup**, which offers the new helper. The new `/api/health` keeps the field names the old app needs. | Read |
| The new server refuses clients below `Client__MinimumVersion` (default 2.0.0) and tells them where to download. | Tested |
| Keep that minimum at 2.0.0 or higher. Version 0.2 knows only the older API: with a lower minimum it fails later, and blames sign-in or the VPN. | Read |
| Setup, when opened by a person, finds the old app and offers to replace it. It imports the list of installed skills, then runs the old uninstaller. `setup --non-interactive` does **not** do this and does not schedule the sync. | Read; the import has automated tests |
| It handles the per-user installer and the MSI (`msiexec /x`). For the all-users installer it asks the person to uninstall it in Windows Settings. | Read |
| The person has to quit the old app from its tray icon first, or setup asks them to. | Read |
| Starting the new server upgrades the database. **That cannot be undone without a backup.** | Tested on sample data, never on real data |
| `copy-archives` moves archives between stores and checks every file. | Tested between disk and Azurite; never with Artifact Keeper |
| The new server still runs on Artifact Keeper, so the archive move can wait. | Read; the code did not change |
| From 3.0 on, helpers update themselves, if the first one was built with the update key. | Tested on Windows and Linux; see [`release-helper.md`](release-helper.md) |

Not tested anywhere: a real old installation being replaced, real Cursor and VS Code with a remote MCP server, Azure
sign-in for Blob Storage, and the company's own Defender rules. That last one matters most, because self-update depends
on it. In the lab, updates ran with 16 Defender attack surface rules enforced, while the rule in step 4 above only logged
each new helper.

## Suggested route

1. **Bring the private copy up to date** with this repository, keep the changes from step 3 above, and fill in the
   `PORT:` values listed in the [README](../README.md#porting-to-work).
2. **Create the update key** with the owner, before building any helper for users ([steps](release-helper.md)). A helper
   built without it can never update itself, and you would have to ask everyone to download again.
3. **Rehearse the server.** Restore a copy of the real database into a separate PostgreSQL, point a 3.0 server at it on a
   test address, and give it a copy of the archives (or read-only access). Compare package, version and user counts
   before and after, and download several packages.
4. **Rehearse one computer.** Install the exact old app people have, install some skills with it, and point it at the
   test address with the `MarketplaceUrl` policy. Follow the update prompt as a user would. Check that the old app is
   gone, the skills are there, and an agent sees them. Then publish a newer test helper and check that the computer
   updates itself within 15 minutes, with nothing blocked by Defender.
5. **Try it with about five people** on the test address, for a few days. Include each installer type and each agent
   people use.
6. **Prepare the switch.** Write the exact commands, the rollback, and a short message to users: what they will see,
   the one thing to do (quit the old app from the tray, then run the download), and how to reinstall a skill. Show the
   owner all of it.
7. **Switch.** Everyone changes server at the same moment, so choose a quiet hour. Pause publishing, back up the
   database, deploy 3.0, check `/api/health` and a few downloads, and resume. To make the old app insist rather than
   suggest, set `Client__MinimumVersion=3.0.0`; until then old 2.x apps can keep working, so ask the owner which they
   want. Follow progress in the client versions the server records.
8. **Later, on its own day:** move the archives to Azure Blob Storage with the runbook in
   [`azure-blob-storage.md`](azure-blob-storage.md). Do not combine it with the switch.

## Rolling back

- **Before people have moved:** stop 3.0, restore the database backup, start the old server. Anything published in
  between is lost, which is why publishing is paused.
- **After people have moved:** the 3.0 helper needs the 3.0 server. Fix forward: publish a fixed helper, which installs
  itself, or a fixed server. Agree with the owner beforehand on the point after which you no longer go back.
- Keep the last old installer and its server image until the owner says otherwise.

## Delete afterwards

These parts exist only for this move. Remove them in the public repository too, once they have no use left:

| When | What |
| --- | --- |
| Nobody has the old app | `crates/agent-plugins-cli/src/commands/setup/desktop.rs`, `crates/agent-plugins-core/src/state/upgrade.rs`, and the setup steps that call them |
| Same, and `Client__MinimumVersion` is 3.0.0 or higher | The portal's offers for older helpers (`isCurrentHelper` in `website/src/agent-choices.ts`) |
| The archives are on Blob and the rollback window is over | The Artifact Keeper code in `server/src/storage.rs`, `copy-archives`, and their settings |
| All of it is done | This file and the README line that points to it |

Never edit or delete scripts in `server/migrations/`.
