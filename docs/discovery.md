# Company guidance pilot

An employee asks “What went wrong overnight?” The assistant sends a few topic words to the marketplace, selects a relevant procedure and reads a reference if needed. Guidance stays in the conversation. Existing installations, invocation preferences and tool connections keep their own lifecycle.

## Set up a Windows pilot

1. Deploy the Rust API with the `AgentDiscovery` database migration. Set `Server__PublicBaseUrl` to the HTTPS origin that employees can open in a browser. Check Windows sign-in to `/api/v2/me` and compare the account with `agent-plugins whoami`. Review links require the same person in the browser. Never enable development headers for this deployment.
2. Install the signed CLI in its stable location. For a pilot participant, close the target app, preview the change, then apply it in that person's Windows profile.

   ```powershell
   agent-plugins setup-discovery claude-desktop
   agent-plugins setup-discovery claude-desktop --apply
   ```

   The adapter chooses the MSIX package's virtualized profile if present or the roaming configuration otherwise. Launch Claude once before setup. The command adds one entry named `agent-plugins-discovery` with the absolute CLI path and the argument `discovery-bridge`. It refuses to overwrite a different entry. Other supported setup targets are `cursor`, `grok-build` and `claude-code`. Each target requires its own explicit setup.

3. Restart the app and check that it can call `get_preferences`. Verify local MCP is allowed by IT and available inside the actual Cowork session. Successful startup in Desktop chat alone does not qualify Cowork. The bridge uses the same marketplace authentication as the CLI. Requests stay on the private network. The returned guidance becomes part of the host model's context.
4. Make the optional [Claude plugin](../marketplace/enterprise/) available to the pilot. It contains one short skill. The local connection is configured separately so the plugin carries no machine path or credentials. Build the upload from the repository root with Python 3.

   ```sh
   mkdir -p target
   (cd marketplace/enterprise && python3 -m zipfile -c ../../target/agent-plugins-claude.zip .claude-plugin skills)
   ```

5. Ask the assistant “Help me set up Agent Plugins.” Choose Automatic or Manual. A new or skipped profile stays Manual. Automatic takes effect after the employee opens and approves the link. Ask the assistant to check the result. No user needs Git or a shell for this step.

The service speaks stateless MCP over HTTP POST at `/api/v2/mcp`. The signed client forwards newline-delimited JSON-RPC over stdio, supports JSON replies and reapplies local restrictions. The API uses the existing enterprise authentication schemes. There is no public OAuth connector, inbound cloud tunnel or support for running uploaded commands. Direct HTTP clients cannot see machine-local settings. Use the bridge for managed desktops.

## Control what the assistant sees

- Manual denies `discover`, `read_skill` and `read_reference` on the server. `search_marketplace` is for explicit requests in either mode and returns up to five visible package links, including community work. It supplies no automatic selections. CLI users can also use `search`, `show` and `export`.
- Automatic uses eligible personal and official content plus recommendations from the caller's teams and official curators. Membership comes from the current marketplace identity, including direct assignments and configured group mappings. The bridge filters conflicting local pins and manual overrides. Revocation, changed visibility, exclusions and loss of membership take effect on the next request.
- “Only use official sources”, “stop taking suggestions from operations” and “never pick this guide” map to `update_preferences`. Restrictions take effect immediately. Expanding access, publishing, sending feedback and changing endorsements require a single-use review link. Links expire after ten minutes. The server stores the draft until it is consumed or swept after expiry. Never paste confidential records into a draft.
- Installing the bridge or helper explicitly adds its tool descriptions or skill description to that app. Switching to Manual blocks automatic reads but leaves these user-managed integrations installed. For zero added startup context leave both out, or remove the connection and disable the plugin in the host. Existing conversations can still contain previously returned text.

```sh
agent-plugins onboard --json
agent-plugins preferences set --mode automatic --json
# Exit 3 supplies error.details.reviewUrl. Continue after personal approval.
agent-plugins preferences show --json
agent-plugins discover "overnight processing" --json
agent-plugins explain operations/runbooks/overnight --json
agent-plugins use operations/runbooks/overnight --selection "$selection" --json
agent-plugins use operations/runbooks/overnight --selection "$selection" --reference references/recovery.md --json
agent-plugins preferences set --exclude team:operations
agent-plugins preferences set --include team:operations
agent-plugins preferences set --official-only true
agent-plugins preferences set --mode manual
```

Use the selection from a current result. Each result identifies the source, component, version and dependency count. A selection is bound to the caller and immutable content. Reads verify the archive digest and component fingerprint. Follow `nextOffset` only as needed. Reads are capped at 8,000 UTF-16 code units and list up to 25 reference paths. The service accepts up to 512 characters of topic keywords. Do not send a prompt, client name, file or transaction details as a search query.

## Publish, endorse and report

Ask the assistant to write a guide and share it with the intended audience. `publish_skill` accepts one SKILL.md with frontmatter, defaults to private and shows the proposed content, version and audience for review. Private includes namespace members and any existing share list. It cannot replace a Git-owned package or discard sibling files. Use the [CI path](ci.md) for repository-managed content, larger packages and remote servers. Check for existing guides before adding another.

Team owners can recommend a visible component from any publisher. The review page shows the current guide, changed files or remote endpoint. An official curator can use `official` as the recommending source. Recommendations never grant access. A changed sibling leaves an unchanged guide eligible. A changed guide needs renewal. Until then the last reviewed version can be served while accessible and eligible. Withdrawing that version stops the fallback. Older records with unknown inspection results stay out of Automatic until republished or successfully revalidated through an explicit endorsement review.

```sh
agent-plugins endorse operations analyst/runbooks/overnight
agent-plugins endorse operations analyst/runbooks/overnight --remove
agent-plugins inbox operations --status open --json
agent-plugins resolve 42
```

The `feedback` tool prepares a report for the package maintainers. Include the actual version used and a sanitized description of the problem. The signed-in reporter reviews the text before delivery. The existing package inbox and resolution notifications work for both publication paths.

A dependency marked `check-host-connection` is visible and eligible in the marketplace. Verify it in the host before use. `unavailable` covers missing, inaccessible or unapproved dependencies. Never treat an endorsement or guide as permission to install, connect or execute a tool. Use existing explicit setup and `mcp test` when needed.

## Cloud workers

Use a scoped read token restricted to a bundle when possible. Alternatively configure a machine issuer under `Auth:Machines` and map its exact prefixed account with `Auth__WorkloadReaders__operations__0=app:<object-id>`. This grants team member read access. Existing publisher bindings remain additive, so use a dedicated reader identity. Pass its token via the worker's secret mechanism in `AGENT_PLUGINS_TOKEN`. Use a separate state directory or container per identity and pin every exported version in the worker configuration.

```sh
agent-plugins export operations/runbooks@1.0.0 --out ./worker-guides --format portable --json
```

Workers do not inherit employee preferences or call the interactive MCP tools. A worker responsible for publishing needs a separate pipeline identity.

## Verify and roll back

Before enrolling people, verify the signed executable, Windows sign-in, browser review, restart and local MCP availability in each real host. Exercise an endorsed guide, an unrelated question, a withdrawn release, a missing dependency and a fresh Manual session. Confirm a normal task leaves shared skills folders untouched. Record the [pilot scorecard](../AGENT_DISCOVERY_PLAN.md#pilot-scorecard). If a host blocks the bridge, use explicit marketplace browsing and Cowork export until a supported connection is available.

Set `Server__DiscoveryEnabled=false` and restart the API to pause automatic searches and reads without erasing preferences. For each configured app, preview `agent-plugins setup-discovery claude-desktop --remove`, then add `--apply` and restart it. Disable the optional plugin separately. The normal catalog, publishing, feedback, sync and installed servers continue to work.
