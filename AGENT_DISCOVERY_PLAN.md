# Agent Plugins plan for discovery, onboarding and user control

**Status** — Approved for implementation. The [MCP pilot and verification guide](docs/discovery.md) records the implemented scope, rollout defaults and outstanding host tests. This document also describes later milestones.

A new employee should be able to ask “What went wrong overnight?” and get the team's procedure and relevant tools without knowing what to install. An experienced user should be able to run the same assistant with **zero extra startup context from discovery**. Both should be able to publish a better procedure and report problems without learning how its owner maintains it.

## Product decisions

- **Two modes.** Automatic lets the agent find relevant capabilities. Manual leaves discovery and acquisition to explicit requests. Exceptions belong in preferences. There is no third mode.
- **One catalog.** Skills carry knowledge, references and workflows. Internal and third-party remote MCP servers provide tools. A skill can depend on a separately maintained server. Bundles remain useful for deliberate setup.
- **Easy publishing, deliberate distribution.** Visibility controls who can find a package. Endorsements determine which visible items qualify for automatic discovery. Neither grants permission to connect a system or perform an action.
- **One experience across sources.** Authors can publish directly or through Git and CI. Consumers use the same discovery and feedback workflow for both.
- **MCP first.** Serve guidance through the authenticated marketplace API. Use one optional Claude helper and a desktop bridge. Share the discovery rules with the CLI and verify support on managed Windows clients.

## What users experience

### First run and upgrades

Offer the same single choice in the desktop app and through “Help me set up Agent Plugins.” A copyable first-run prompt can call the CLI directly from a shell-capable assistant before any skill exists. Show a few examples based on resolved teams, without loading their instructions.

> Should your agent automatically find and use relevant skills from your organization?
>
> **Automatic** — Use relevant guidance from me, my teams and official sources. Ask before connecting new tools.
>
> **Manual** — Let me choose what to find and install. Keep my current setup.

Recommend Automatic on fresh installs. Keep proactive discovery off until the person chooses. On upgrade, offer the choice once, preserve existing installs, pins, invocation settings and MCP connections, and keep a skipped choice available in Settings. Keep [starter bundles](src/lib/onboarding.ts) available as separate, deliberate installs.

Use one revised [official helper](marketplace/skills/agent-plugins/SKILL.md). Load publishing, feedback and troubleshooting instructions only on request or when the user accepts an offer. Track whether onboarding added the helper. On switching to Manual, remove the managed discovery entry from startup and keep it out on the next sync. If the user installed their own copy, leave it intact and offer to disable its invocation or remove it. Explain the effect on apps that share a directory.

| Behavior                                       | Automatic                                                         | Manual                                                              |
| ---------------------------------------------- | ----------------------------------------------------------------- | ------------------------------------------------------------------- |
| New startup context                            | Small official discovery skill only                               | None by default. Optional explicitly invoked helper where supported |
| Unprompted lookup                              | Own, official and team-endorsed candidates, subject to exclusions | Off                                                                 |
| Explicit search                                | All visible packages, including community contributions           | Same                                                                |
| Fetch for this task                            | Eligible guidance on demand                                       | Explicit inspection through `show` or `export`                      |
| Permanent install or new MCP connection        | Explicit install intent and existing approval rules               | Same                                                                |
| Managed updates and installed skill invocation | Existing settings apply                                           | Same                                                                |

Automatic fetches guidance for the current task. “Keep this installed” makes it persistent. Show a short plan when a change will touch shared folders or other apps. The agent can explain what it used on request.

### Changing preferences in conversation

| User request                                  | Effect                                                                                                                                 |
| --------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| “Only use official sources automatically.”    | Limit Automatic to official packages, excluding personal and team suggestions.                                                         |
| “Stop taking recommendations from this team.” | Remove that endorsement source. Other qualifying sources still count.                                                                  |
| “Never pick this skill automatically.”        | Exclude the component across all automatic discovery paths. If installed, offer to change its invocation setting too.                  |
| “Switch to Manual.”                           | Stop proactive lookup and automatic acquisition. Disable the managed discovery helper. Preserve separately installed skills and tools. |
| “Why did you use that?”                       | Explain the matched task, publisher, endorsement, version and local preference.                                                        |

Persist preferences per account and device in the existing local state store. A deployment can supply the same choices declaratively. Project suggestions may narrow choices or recommend additions. They cannot silently expand them.

**Preference changes.** When the user requests a restriction, apply it immediately. Examples include switching to Manual or excluding a skill. Enabling Automatic, adding a source, removing an exclusion or resetting to broader defaults requires a preview and user confirmation. Compare the effective settings, including for mixed changes. Apply the whole change or none of it. Record the outcome in local history.

For changes that expand discovery, noninteractive requests return `approval_required` (exit 3), the exact changes and a route to Settings. Confirm once in a trusted host or desktop surface. A deep link opens the preview only. Ignore requests originating in fetched content. Bind the confirmation to that account and change, then recheck the result. Without a confirmation surface, leave settings unchanged. Workers obey their deployment policy and never prompt.

**Boundary of control.** In Manual, `discover` and `use` return a policy denial before fetching data. The helper must never retry a denial via explicit commands. Users retain `search`, `show`, `export` and `install`. An assistant with unrestricted shell access can still run those commands. Agent Plugins controls its own discovery path. It cannot certify intent from a flag, erase earlier conversation content or govern unrelated tools.

## How discovery works

For a company-specific task, use existing relevant guidance first. If needed, make one focused lookup per distinct task. Skip generic questions. Stop on no match. Search community packages only when requested.

1. **Resolve the caller.** Return only visible packages and applicable endorsements. Give the helper a compact summary of eligible sources. Avoid putting raw groups from `whoami` or unrelated personal details into the prompt.
2. **Apply policy before ranking.** Check deployment restrictions, local mode, exclusions, effective manual invocation, pins and host compatibility. Filter revoked, withdrawn, deprecated and inaccessible content. If required preferences or facts are unreadable, skip automatic use. Filter ineligible components before downloading archives.
3. **Rank individual skills and servers on the marketplace.** Send short topic words and enforce machine-specific restrictions in the CLI and bridge. Score partial matches across names, descriptions, tags, aliases and example requests. Prefer exact identifiers and penalize negative examples. Use team and project context to break close ties. Set a minimum score on development examples and freeze it before evaluation.
4. **Return zero to five short candidates.** Include component ID, version, purpose, match reason, publisher, prerequisites and approval state. If two candidates lead to materially different outcomes, ask a task-specific question. Keep instructions and full tool schemas out of results.
5. **Recheck before use.** Verify access, endorsement where required, selected version, digest, contents and local policy. If eligibility changed, stop. Never substitute a different release, sync unrelated packages or load siblings.

### Loading one skill for one task

Bind `use` to the version and digest returned by `discover`. Return the selected `SKILL.md` inline with a short list of available references. A later `use` call can request one named reference from the same component and version. Recheck eligibility on every call. This works across separate CLI processes without leaving a directory for the assistant to manage.

Reuse the archive download and verification code. Read only approved content from a verified archive, with temporary staging outside watched folders. Clean up before returning and sweep abandoned staging on the next launch. Never hand out an unrestricted cache path. Respect the task's context budget by offering sections for large documents.

Keep prompts and repository contents out of discovery requests. Scope the catalog, ETag, package cache, temporary files, preferences and history by marketplace and stable caller identity. On an identity change or uncertain identity, never reuse another caller's state. Invalidate temporary access on mode change, revocation or lost membership. Allow clearly labeled stale results only for explicit offline search with a known matching identity.

### Publishing metadata and quality

Use the portable description for purpose and trigger conditions. Put optional aliases, short positive and negative examples, tags and `dependsOnMcp` component IDs in one documented `SKILL.md` metadata format shared by direct, Git and portal publishing. Limit field sizes and index each component separately. Existing packages remain valid.

The publishing agent drafts metadata, checks for similar packages and offers to improve an existing one. Allow distinct alternatives. Keep validation and secret checks mandatory. Warn about vague triggers, overlap and weak examples.

**Automatic eligibility needs positive evidence.** Only [verified archive contents](server/src/discovery/guidance.rs) and an explicit non-manual flag in [skill facts](server/src/facts.rs) qualify. The [extension check](crates/agent-plugins-package/src/staging.rs) alone cannot establish that a skill contains only guidance.

Record content status per component as `guidance-only`, `scripted` or `unknown`, plus its invocation setting and content digest. For the pilot, restrict automatic loading to validated Markdown and plain-text guidance. Treat unsupported files, failed inspections and missing facts as unknown until validated. Check the selected content again at use. Scripted and unknown items remain available in explicit search.

### Endorsement and promotion

A team owner can endorse a visible package or component from any publisher and later remove that endorsement. A personal contribution can earn team distribution without transferring ownership. An authorized official maintainer can recommend it company-wide. Record who endorsed what and when. Let users inspect and exclude the publisher, endorsing team or item.

Show a team recommendation list alongside starter kits. Keep it separate from installable bundles, which can grant access to private items. Endorsement never shares, installs or approves a dependency. Losing a team or endorsement removes that route to future discovery. Explicit installations still follow the existing access, update and revocation rules.

**Review the component.** A package endorsement covers the components reviewed at that time. For each one, record its stable ID and a fingerprint of its [directory contents](crates/agent-plugins-package/src/digest.rs), discovery metadata, invocation rules and dependencies. For servers, include the connection specification. Keep the package digest for archive integrity.

| Release event                                                                                  | Automatic discovery                                                                                                                                                     |
| ---------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| CI changes skill B in a package containing A and B                                             | A stays eligible when its fingerprint is unchanged. New components receive no inherited endorsement.                                                                    |
| A changes                                                                                      | Show the owner a diff and one-step renewal. Explicit search shows the live release. For endorsed use, resolve the last reviewed version only while it remains eligible. |
| The reviewed release is withdrawn, inaccessible, incompatible with a pin or no longer approved | Stop using it. Never silently fall forward or downgrade an installed copy.                                                                                              |

For pending reviews, the server must supply the eligible reviewed version, its metadata and archive digest separately from the live listing. Do not expose older material the caller can no longer access. Label the version actually used. Removing an endorsement ends that route immediately on recheck. Personal and official sources remain independently eligible subject to the same content, approval and preference checks. Team publication alone gives no automatic distribution.

### Tools and dependencies

For example, a business author publishes `contoso/morning-report` using a remote MCP server maintained by engineering. Several skills can reuse the same connection. Resolve each dependency by namespace, package and server component, including those bundled with a skill. Verify an existing binding in the target host. A matching display name alone is insufficient.

| Connection state                    | Agent behavior                                                                                                            |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| Available and approved in this host | Reuse it within the caller's existing permissions.                                                                        |
| Missing or changed                  | Explain endpoint, purpose, affected apps and approval needed. Use the existing installation and test flow after approval. |
| Denied, unavailable or unsupported  | Explain what cannot run and offer any useful guidance that works independently.                                           |
| Configured but needs reload         | Report the required reload. Claim readiness only after verification.                                                      |

Keep the existing [remote-only validator](crates/agent-plugins-package/src/validate.rs) and bridge for internal and third-party servers. Respect server review, sign-in and operation-level permissions. Even plain text can request consequential actions, which still require normal host and user authorization.

## Identity and deployment

| Caller                                    | How to resolve context                                                                                                                                                      | What to verify                                                                                                                                     |
| ----------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| Employee on Windows                       | Reuse working Windows authentication. Add Entra sign-in where needed. Map selected directory groups to marketplace teams alongside direct memberships.                      | Both sign-in paths resolve the same account. Joining or leaving a team affects the next verified lookup. Missing group information grants nothing. |
| Autonomous cloud worker                   | Use a scoped read token for the prototype. Add read-only workload identity bindings for the pilot. A locked Manual manifest explicitly requests pinned packages via export. | No desktop, prompts, mode expansion or publishing rights. Reject undeclared packages.                                                              |
| Cloud service acting for a person (later) | Require supported delegation and user preferences within service limits.                                                                                                    | Never infer delegation from a username. Require explicit selection if preferences are unavailable.                                                 |
| Publishing pipeline                       | Keep scoped CI publishing and repository provenance.                                                                                                                        | Publishing permission remains separate from runtime access and endorsement.                                                                        |

Verify directory group identifiers, incomplete membership information and Windows sign-in in the target environment. Link identities through a verified mapping to a stable marketplace account, including when Windows and Entra names differ. Test user and read-only workload identities from the same tenant together. Prove the worker can fetch its declared package and receives a denial on publish. Do not enroll it as a CI publisher.

Use a separate state directory per worker identity in the prototype. Require caller isolation tests before reusing workers. Defer delegated cloud access until preferences and identity can be resolved reliably.

## Publishing and feedback

1. A user says “Share this procedure with my team.” The agent drafts a reusable skill and examples, checks duplicates, validates it, and previews files, audience and changes. Publish after authorization. Keep the first draft private when no audience is specified.
2. A Git-managed package routes edits to its source repository and normal CI process. A marketplace-managed package accepts a direct revision. Keep feedback, ownership history and endorsements attached to the package, with reviewed versions recorded separately.
3. After a concrete failure or verified workaround, the agent may offer to report it once. Preview the recipient, package version, expected result, observed result and optional fix. Send only with approval. Exclude transcripts, sensitive business data and raw logs. Use the existing bug and improvement categories. Update the [feedback instructions](marketplace/skills/feedback/SKILL.md) to allow this offer without changing the approval requirement.
4. The maintainer's agent reads the same inbox, groups duplicates and reproduces the issue. It can prepare a source change or direct revision and add a regression example. Resolve the report against the published fix. Reporters need no repository access.

## Implementation map

The following commands describe the proposed interface. See the [existing CLI reference](docs/cli.md) for commands available today. Reuse the JSON envelope, typed errors and noninteractive behavior. Make a repeated request safe to retry.

| Area         | Existing starting point                                                                                                       | Proposed addition                                                                                                                                                                     |
| ------------ | ----------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Discovery    | [CLI search](crates/agent-plugins-cli/src/commands/discover.rs), [catalog service](server/src/access/catalog.rs)              | Keep explicit `search` and `show`. Add `discover <task>` and `use <component>` for bounded results and temporary access.                                                              |
| Preferences  | [Invocation overrides](crates/agent-plugins-core/src/invocation.rs), desktop settings                                         | Add `onboard`, `preferences show/set/reset`, `context` and `explain <id>`. Preview changes. Show a short local history of supplied IDs, versions and reasons without storing prompts. |
| Identity     | [User directory](server/src/auth/directory.rs), [CLI authentication](crates/agent-plugins-core/src/marketplace.rs)            | Extend `whoami` with effective discovery sources. Add read-only workload bindings alongside the current machine publisher mappings.                                                   |
| Endorsements | [Team service](server/src/access/teams.rs)                                                                                    | Add team and official endorsement operations, audit history and caller-specific catalog data. Refresh the catalog ETag when eligibility changes.                                      |
| Skill facts  | [Validator](crates/agent-plugins-cli/src/bin/validate-source.rs), [delivery model](crates/agent-plugins-core/src/delivery.rs) | Carry component tags, examples, manual invocation, dependencies and verified script status through to the client. Preserve unknown values for older releases.                         |
| Authors      | [Official skills](marketplace/skills/), [feedback service](server/src/inbox/mod.rs)                                           | Keep a short entry point with optional references. Revise reactive instructions, preserve existing explicit workflows and expose inbox reading and resolution in the CLI.             |

Keep access checks on the server and machine-specific choices in the shared client core. Recheck both at acquisition. Desktop, CLI and any future MCP interface must agree on the outcome for the same caller and settings. Include API schema regeneration, old-client compatibility and migration tests with each change.

### Proposed CLI walkthrough

On a fresh installation, the agent can preview onboarding and request Automatic. The second command returns exit 3 with a confirmation action. No discovery runs while approval is pending.

```sh
agent-plugins onboard --json
agent-plugins preferences set --mode automatic --json
```

After the user confirms, read back the effective mode. The example assumes an eligible guide and approved connection. Here `$selection` represents the opaque selection ID returned for this result by `discover`. It identifies the candidate and confers no permissions. The final command responds to a subsequent request to switch to Manual.

```sh
agent-plugins preferences show --json
agent-plugins discover "overnight processing failures" --json
agent-plugins explain contoso/operations/overnight --json
agent-plugins use contoso/operations/overnight --selection "$selection" --json
agent-plugins preferences set --mode manual --json
```

Use an empty result for no match. Return distinct reasons and next steps for a policy denial, changed version, pending approval or unsupported host. Never silently broaden a search or ask for approval repeatedly.

## Delivery and acceptance

### 0. Test the business desktop before building the pilot

The [desktop adapter](crates/agent-plugins-core/src/adapters.rs) uses an uploaded plugin for Claude Desktop and Cowork. Test the real first-run path in a host without direct CLI access. Can the assistant request a short list, load an eligible guide and follow a reference in-session while respecting Manual? Check whether the existing managed bridge can expose those operations under the same policy before proposing a new service.

**Decision gate.** Record support per host, including the effect of shared skill directories and whether changes need a restart. If the path fails, document manual search and plugin export as a fallback. If that host is required for the first cohort, deliver and retest a supported integration before admitting that cohort. A successful CLI demo alone cannot qualify a business desktop.

### 1. Prove one complete task

Use a synthetic team, a multi-skill Git package, a competing community contribution and one approved remote server. On a shell-capable Windows assistant, start with the onboarding choice and a real user request. Run a separate headless Linux test with a pinned manifest.

**Exit test.** With no installed guide, “What went wrong overnight?” triggers discovery, selects the endorsed procedure, reads a reference in a separate call and uses only the approved connection. The task leaves shared skill directories unchanged. After switching to Manual, syncing and starting a fresh session, the same request triggers no lookup. Explicit search still finds the community contribution. The worker can consume its declared package and cannot publish.

### 2. Pilot with teams and power users

Add conversational settings, exclusions, explanations, first-run and upgrade UX, identity integration, publication metadata, the maintainer inbox and missing-connection handling. Run the scenarios below. Record support per host for same-session loading, manual invocation, shared folders, reload and MCP access. Test Cursor, Copilot and Claude Desktop or Cowork before claiming parity.

**Exit test.** A business user can publish a guide, a team owner can endorse it and a colleague can use it and report a problem without Git. A maintainer can fix a Git version through CI. A power user can opt out without disturbing unrelated settings.

### 3. Expand only after the pilot

Enable by cohort. Compare results with the existing search and capture the reasons for missed matches. Local changes still require a supported client. Defer semantic search, reputation scores, automated promotion, automatic PR creation and a dynamic tool gateway until a demonstrated gap warrants them.

**Rollback.** Disable proactive discovery and temporary acquisition independently of ordinary search, managed sync, revocation and publishing. Disable the managed helper, clear temporary content and preserve user choices. Verify rollback on a previously upgraded client.

### Pilot scorecard

Proposed targets use synthetic fixtures and consented pilot observations. They require no production logging of prompts, file paths or tool arguments.

| Test                 | Proposed pass condition                                                                                                                                                                                                                                                                                                                           |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Host behavior        | Use 20 internal tasks and 10 unrelated prompts written without seeing the metadata. In a fresh Automatic session per case, at least 18 internal prompts trigger discovery and select the intended skill. No unrelated prompt triggers a lookup.                                                                                                   |
| Ranking              | Replay each internal query directly. The intended component appears in the first three results for at least 18 of 20. Record trigger misses, ranking misses and incorrect selections separately.                                                                                                                                                  |
| Context growth       | Compare 100 and 10,000 synthetic entries. Startup discovery instructions stay constant, targeting at most 500 tokens in the pilot host. Each lookup returns at most five summaries totaling at most 1,000 tokens. Manual adds zero discovery instructions by default. Measure catalog bytes and cold and warm lookup times on the target desktop. |
| User control         | A noninteractive expansion exits 3 and changes nothing. A restriction applies immediately. After sync and restart, Manual adds no helper and both automatic commands deny. Preserve pins, other apps' skills and individual settings.                                                                                                             |
| Content checks       | A legacy record, failed inspection, extensionless program, excluded skill and manual-only skill never load automatically. A validated guide beside a scripted sibling still works alone.                                                                                                                                                          |
| Git updates          | Change B without disturbing A. Then change A, check the pending diff and reviewed release, withdraw that release and verify the agent stops. Renewal makes the newly reviewed A eligible.                                                                                                                                                         |
| Trust changes        | Revoke an endorsement, remove membership, introduce a script, change an endpoint and simulate stale or missing facts. No newly ineligible acquisition or silent approval.                                                                                                                                                                         |
| Isolation            | Switch callers on the same worker, then go offline. Neither sees the other’s catalog, ETag, files, recommendations, preferences or history.                                                                                                                                                                                                       |
| Failure and recovery | A failed connection, interrupted fetch, offline catalog and unsupported host each produce a usable fallback without a partial install or repeated prompts.                                                                                                                                                                                        |
| Feedback             | A declined draft sends nothing. An approved retry creates one report. A reporter can see resolution without repository access.                                                                                                                                                                                                                    |

## Decisions before rollout

These choices do not block the first prototype. Defaults above are recommendations pending pilot results.

| Decision                                                 | Recommended default                                                               | What could change it                                                                                                    |
| -------------------------------------------------------- | --------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| What happens when onboarding is skipped?                 | Keep discovery off until the user chooses. Preserve existing setups on upgrade.   | Pilot evidence that a clearly disclosed managed default is needed for new installations.                                |
| Does an endorsement follow a changed skill?              | Renew only changed components. Retain the last reviewed release while eligible.   | Measure renewal delays and stale guidance before delegating routine changes to approved pipelines.                      |
| Must the first release cover assistants without a shell? | Test before the pilot. Require a working path for every host in the first cohort. | If the existing bridge cannot support a required host, evaluate a thin remote MCP interface for discovery and guidance. |

The first implementation milestone is complete when a new user gets the right internal procedure in the current conversation, a Manual user gets no unsolicited discovery context, and both can explain and change that behavior.
