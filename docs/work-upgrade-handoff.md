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
5. **Which installer was used?** The per-user one (NSIS), the all-users one, or the MSI. This decides whether people can
   move on their own, so count the computers of each kind. Only the per-user NSIS one is a single click. On a computer:
   `Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*, HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\* | Where-Object DisplayName -eq 'Agent Plugins' | Select-Object PSPath, UninstallString`.
   `uninstall.exe` under `HKCU` is per-user, `uninstall.exe` under `HKLM` is all-users, and `MsiExec.exe` is the MSI.
6. **How is the server deployed, and how is a deployment undone?** Also where PostgreSQL is backed up, and whether a
   restore has ever been tried. Note whether the deployment sets `Client__LatestVersion` or `Client__MinimumVersion`.
7. **Where are the package archives?** Check the storage provider and location in the current deployment. For Azure
   Blob Storage, record the account, container and prefix. Count packages and versions and check for MCP servers.
8. **Which agents do people use, and do they share computers?** Setup and sync are per Windows user.
9. **What builds the company copy?** This repository's own CI (`.github/workflows/ci.yml`) only runs on GitHub. On Azure
   DevOps it has to be rewritten, and the lab's PostgreSQL and Azurite steps with it. `ci/azure-pipelines.yml` is not it:
   teams copy that one to publish their plugins.

## What is already known

"Tested" means it ran, outside the company network. "Read" means someone read the code and nobody tried it.

Most of it was rehearsed in December 2026 in a lab: one Windows 11 computer in a test domain, with real Windows sign-in
and Defender attack surface rules on, a server and database filled by version 2.0.0, and the last Tauri desktop app,
2.0.0, built from this repository without a signature. **None of it was tried on the company's network, with its
installer, or on its data.** If people have an older version than 2.0.0, treat the rows about the old app as "Read".
The code was cleaned up after the rehearsal. That changed publishing, downloads and which agents setup offers, but not
how setup replaces the old app.

### What people see

| Fact | How sure |
| --- | --- |
| The old app compares versions when it starts, and after that at most every 30 minutes. **Refresh does not check.** Status → **Run diagnostics** does. | Tested in the lab |
| Below `latestClientVersion` it shows one small line under the title: "A new version of Agent Plugins is available. Get it". There is no Windows notification, so someone who leaves the app in the tray is never told. | Tested in the lab; the missing notification is Read |
| Below `minimumClientVersion` it shows a red message and a red **Client version** button, which leads to **Update Agent Plugins**. The server refuses the app at once, but the app can look healthy for up to 30 minutes. Installed skills stay on disk. | Tested in the lab |
| Both links open `<marketplace>/#download`, unless the `DownloadUrl` policy says otherwise. The new portal turns that into **My setup** with a **Download update** button, already signed in. | Tested in the lab; the policy is Read |
| Closing the old app's window does not quit it. Its icon is usually hidden behind the **^** arrow beside the clock; right-click it and choose **Quit Agent Plugins**. If it still runs, setup asks for that and changes nothing. | Tested in the lab |
| With the app quit, setup takes one click and under ten seconds: "Agent Plugins updated. 4 installed plugins are still in place." | Tested in the lab |

### The computer

| Fact | How sure |
| --- | --- |
| **Build the helper from a version that contains "Let setup start the old uninstaller" (`setup.rs`, `detach_own_console`).** Before it, setup could never remove the old app when someone opened it by double-click: it kept answering "Quit Agent Plugins from its tray icon, then try again", even though the app was closed. | Tested in the lab, before and after |
| Per-user installer: setup removes the program folder, tray app, startup entry, shortcuts, installed-app entry, PATH entry and link handler. It leaves the app's web cache (a few MB in `%LOCALAPPDATA%`, in a folder named after the bundle `identifier` in the old `tauri.conf.json`) and a small key under `HKCU\Software`. Neither does anything. | Tested in the lab |
| MSI, installed for everyone or for one person: Windows asks "Are you sure you want to uninstall this product?" without naming it, then wants an **administrator's password** for a program from an unknown publisher. Someone who cannot give one is stuck, with the old app still installed and their skills untouched. **Remove it first**, silently: `msiexec /x {product code} /qn`. IT runs that for an everyone install; for a one-person install the person's own account can, without admin rights. Setup then finishes normally and leaves a dead startup or PATH entry. | Tested in the lab |
| All-users installer: setup changes nothing and asks the person to remove the app in Windows Settings. A person without admin rights cannot. **IT has to remove it first**; setup then finishes normally. The person's startup and PATH entries for the old app stay behind and do nothing. | Tested in the lab |
| Installed skills keep the same names and the same bytes, and skills people wrote themselves are not touched. OpenCode, GitHub Copilot CLI and pi listed them all before and after. | Tested in the lab; Cursor was found by setup, but nobody looked inside it |
| Setup offers pi like any other agent. **Build from a version that contains "Offer pi in setup"**: before it, someone whose only agent was pi could not finish setup. pi gets skills only, because it takes no MCP servers. | Read; the old limit was tested in the lab |
| **Build from a version that contains "Keep installed skills working on their own after the upgrade" (`invocation.rs`, `keep_installed`).** Before it, the first sync changed every skill people already had to run only when asked for by name, without saying so. | Tested in the lab, before and after |
| Skills installed **after** the upgrade run only when asked for by name. The old app followed the publisher's setting. `agent-plugins config invocation <team>/<package> --auto` changes it for one person; the portal does not offer it. | Tested in the lab |
| Setup survives trouble. Stopped halfway, it finishes when opened again. With the server unreachable it still replaces the app, says the marketplace did not get the update, and the next sync catches up. Opening an old download again puts the older helper back until the next sync. | Tested in the lab |
| The first sync may print "removed … from agents no longer found or kept out". The skills are still there: it only stops tracking agents that setup did not connect. | Tested in the lab |
| OpenCode is found by its `opencode` command. A computer with only the OpenCode desktop app, without that command, does not show it. | Read |
| `setup --non-interactive` does **not** replace the old app and does not schedule the sync. | Read |
| Going back works: installing 2.0.0 over 3.0 opens with all skills. It takes over the link handler, and the 3.0 sync task keeps running beside it. | Tested in the lab |
| From 3.0 on, helpers update themselves, if the first one was built with the update key ([how](release-helper.md)). A scheduled sync fetched a newer helper and swapped it in within 20 seconds, with nobody doing anything. | Tested in the lab with a throwaway key |
| **The sync task does not run on battery power** (a Windows default for tasks made with `schtasks`). An unplugged laptop gets no skill updates, removals or helper updates until it is plugged in. The old app had no such limit. | The setting was checked in the lab; nobody tried it on a laptop |

### The server

| Fact | How sure |
| --- | --- |
| Starting the new server upgrades the database within a second or two. In the lab every row and every old column stayed the same, except the unused `McpUsage` table, which is dropped. Every package still downloaded with the same digest. | Tested in the lab with a small database made by a 2.0.0 server; never on real data |
| **That cannot be undone without a backup.** The old server refuses to start on an upgraded database ("Unrecognized or incomplete migration history"). Restoring the backup and starting the old server works. | Tested in the lab |
| **`Client__LatestVersion` and `Client__MinimumVersion` survive the upgrade if the old deployment sets them.** The old release guide said to set them for each release. A leftover `Client__LatestVersion=2.x` means the old app never mentions 3.0. Remove both, and check that `/api/health` says `latestClientVersion` 3.0.0. | Tested in the lab |
| The new server refuses clients below `Client__MinimumVersion` (default 2.0.0) and tells them where to download. | Tested |
| Team pipelines copied from the 2.x templates keep working: every option they use still exists. One that sets `CLI_SHA256` stops at the switch, because the file it downloads changes. | Read |
| The old app expected a package `official/publish`. The 3.0 helper brings its own `publish` skill, so people who have both see two. Revoke the package once nobody uses the old app: that removes it from every computer. | Read |
| Keep that minimum at 2.0.0 or higher. Version 0.2 knows only the older API: with a lower minimum it fails later, and blames sign-in or the VPN. | Read |
| Old 2.0.0 apps, command-line tools and scoped CI tokens keep working against the 3.0 server: browsing in the app; installing, publishing and exporting with the command-line tool. | Tested in the lab |
| An old installer and `manifest.json` left in the downloads folder do no harm. The server no longer reads that file: the portal takes the helper's version from the signed `windows-x64/update.json`. | Tested in the lab; the change of file is covered by a test |
| Added after the rehearsal: the upgrade also removes the four sample systems and the unused approved groups from the taxonomy (`TaxonomyCleanup`), so its list of systems starts empty. An admin adds the company's own under **Admin → Taxonomy**. | Tested on an empty database |
| `copy-archives` copies retained archives to Azure Blob Storage and verifies their size and SHA-256 against PostgreSQL. | Tested between disk and Azurite, with no test against Artifact Keeper or live Azure |
| With `Storage__Provider=Blob`, the server uses the configured Azure container. Older provider settings still work during migration. | Read in `server/src/storage.rs` |

Not tested anywhere: an old installation on a company computer, real Cursor and VS Code with a remote MCP server, Azure
sign-in for Blob Storage, and the company's own Defender and SmartScreen rules. Those last ones matter most. In the lab,
Edge was told to trust the marketplace's address, so nobody saw what SmartScreen says about an unsigned download. The
rule in step 4 above was set to log rather than block, and Defender could not reach its cloud service while the helpers
ran. **So "nothing was blocked" in the lab says nothing about a company computer.**

## Suggested route

1. **Bring the private copy up to date** with this repository, keep the changes from step 3 above, and fill in the
   `PORT:` values listed in the [README](../README.md#porting-to-work). Check that the commits named in the table above
   are in it, and that the company's CI builds and tests it.
2. **Create the update key** with the owner, before building any helper for users ([steps](release-helper.md)). A helper
   built without it can never update itself, and you would have to ask everyone to download again.
3. **Rehearse the server.** Restore a copy of the real database into a separate PostgreSQL, point a 3.0 server at it on a
   test address, and give it a copy of the archives (or read-only access). Compare package, version and user counts
   before and after, and download several packages.
4. **Rehearse one computer.** Install the exact old app people have, install some skills with it, and point it at the
   test address with the `MarketplaceUrl` policy. Use a real company computer and an account without admin rights.
   Then, as a user would:
   - Start the old app and follow "Get it". Download in the browser and open the file **by double-click**, not from a
     terminal: that is where setup used to fail. Write down everything Edge, SmartScreen and Defender show.
   - Try once with the old app still running, then quit it from the tray and click **Update Agent Plugins**.
   - Check that the old app is gone from the tray, the Start menu and Installed apps, that the skills are there, and that
     each agent lists them. After the next sync, check that an agent still picks a skill on its own.
   - Publish a newer test helper and check that the computer updates itself within 15 minutes, on mains power, with
     nothing blocked. On a laptop, also see what happens on battery.
5. **Try it with about five people** on the test address, for a few days. Include each installer type and each agent
   people use. For computers with the MSI or the all-users installer, have IT remove the old app first, and try that
   removal here too.
6. **Prepare the switch.** Write the exact commands, the rollback, and a short message to users: what they will see,
   the one thing to do, and how to reinstall a skill. Do not rely on the old app to tell them: its notice is one small
   line that people who keep it in the tray never see. Show the owner all of it. A message that matched the rehearsal:

   > Agent Plugins has a new version. Your skills stay where they are.
   > 1. Click **^** beside the clock, right-click the Agent Plugins icon and choose **Quit Agent Plugins**. Closing its
   >    window is not enough.
   > 2. Open the marketplace, go to **My setup** and click **Download update**. Open the file.
   > 3. Click **Update Agent Plugins** and wait for "Agent Plugins updated".
   >
   > From now on it updates itself, and you find new skills in the marketplace instead of the app. A skill you add from
   > now on runs when you ask for it by name.

7. **Switch.** Everyone changes server at the same moment, so choose a quiet hour. Pause publishing, back up the
   database, remove any old `Client__LatestVersion` and `Client__MinimumVersion`, and deploy 3.0. Check that
   `/api/health` says `latestClientVersion` 3.0.0, try a few downloads, and resume. Apps that are already open notice
   within 30 minutes. To make the old app insist rather than suggest, set `Client__MinimumVersion=3.0.0`; until then old
   2.x apps can keep working, so ask the owner which they want. Follow progress in the client versions the server
   records.
8. **Verify archive storage.** If the deployment already uses Azure Blob Storage, confirm `Storage__Provider=Blob`
   and the expected container and prefix. Otherwise, schedule a separate [archive cutover](azure-blob-storage.md#cutover)
   after the server upgrade. Copy and verify the archives before switching to Blob.

## Rolling back

- **Before people have moved:** stop 3.0, restore the database backup, start the old server. The backup is not optional:
  the old server refuses a database that 3.0 has opened. Anything published in between is lost, which is why publishing
  is paused.
- **One person who has to go back:** install the old app again; their skills are still there. Also remove the scheduled
  task named `AgentPluginsSync-…`, or both versions manage the same skills.
- **After people have moved:** the 3.0 helper needs the 3.0 server. Fix forward: publish a fixed helper, which installs
  itself, or a fixed server. Agree with the owner beforehand on the point after which you no longer go back.
- Keep the last old installer and its server image until the owner says otherwise.

## Delete afterwards

These parts exist only for this move. Remove them in the public repository too, once they have no use left:

| When | What |
| --- | --- |
| Nobody has the old app | `crates/agent-plugins-cli/src/commands/setup/desktop.rs`, `crates/agent-plugins-core/src/state/upgrade.rs`, and the setup steps that call them. Also `keep_installed` in `invocation.rs`, the import without a version in `reconcile.rs`, `directory_digest_with_leftovers` in `digest.rs`, and links that pass the address directly (`main.rs`) |
| Same, and `Client__MinimumVersion` is 3.0.0 or higher | The portal's offers for older helpers (`isCurrentHelper` in `website/src/agent-choices.ts`) |
| No pipeline or skill copy from before 3.0 is left | `--dry-run` as another name for `--preview` in `publish` and `publish-repo` (`cli.rs`) |
| The archives are on Blob and the rollback window is over | The Artifact Keeper code in `server/src/storage.rs`, `copy-archives`, and their settings |
| All of it is done | This file and the README line that points to it |

Never edit or delete scripts in `server/migrations/`.
