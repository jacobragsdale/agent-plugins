# Agent Plugins action inventory

This review covers the web portal and its on-page reviews and the local setup window. Each row describes a control or a family of equivalent controls, including the feedback to look for. Repeated plugin cards, table rows, per-agent settings and links supplied by authors appear once per behavior. Available actions depend on permissions, installed agents, package type and device state.

## Navigation and preferences

| Action or input | What the user sees |
| --- | --- |
| Skip to content | The keyboard link moves focus past the header. Route changes focus the main area. |
| Agent Plugins logo, Discover | Return to recommendations and search. The active section is underlined. |
| My setup | See this computer’s agents, sync status, installed plugins and hidden items. |
| Teams | Open the team directory. |
| Admin | Open the dashboard. Only administrators see this link and its search command. |
| Publish or the plus icon | Open the publishing choices. The icon keeps its accessible name on small screens. |
| Quick search, Ctrl K or Command K | Open the command palette. Typing filters destinations and visible plugins by name, description, ID, team and tags. |
| Navigate commands | Discover, My setup, Teams, Publish, Admin, Explore all plugins, Browse skills and Browse MCP servers take the user straight to that view. |
| Plugin search hit | Click or use arrows and Enter to open the plugin. Hidden plugins stay out of the palette. Escape dismisses it. |
| User menu | Open personal appearance controls. Selected options show the current preference. |
| Mode | System, Light and Dark change the color scheme. |
| Density | Comfortable and Compact change spacing in supported controls. |
| Motion | Full and Reduced change animation preferences. |
| Close, Escape, click outside | Dismiss menus and dialogs where available. Closing a guide leaves the underlying page in place. |
| Dismiss notification | Remove transient feedback. Refresh also leaves its result next to the control. |
| Copy controls and authored links | Copy buttons provide clipboard feedback. Links inside rendered descriptions and files follow their supplied destinations. External sites control their own sign-in and errors. |

## Discover and search

| Action or input | What the user sees |
| --- | --- |
| How it works | Open a short explanation of plugins and setup without leaving the catalog. |
| Search plugins or / | Focus the task search. Typing updates results and URL after a short delay. No submit step. |
| Clear search or Escape in the field | Remove the query. The clear button returns focus to search. |
| All plugins, Skills, MCP servers | Jump straight from Discover to the full catalog or one type. Counts and the active type give context. |
| Starter bundle name, View bundle | Inspect the members before installing. The card also offers direct installation. |
| See all official | Open the full catalog with the Official filter applied. |
| Recommendation, result or bundle member title | Open plugin details for the selected ID. |
| Install on a card | Start setup or open the review dialog on this page. See installation below. |
| Installed on a plugin card | Go to My setup to manage the installation. |
| Hide | Remove the suggestion from recommendations and search. The message points to Restore in My setup. |
| Result type tabs | Switch between all results, skills and MCP servers. The URL carries the search context. |
| All, Official, Team, Community | Narrow by quality. Select the active tier again or choose All to clear it. |
| Filters | Open or dismiss the extra filter controls. Selections update results directly. |
| Quality and Published by | Choose a tier or a publisher. The active filter appears with the results. |
| Installed, Restricted | Toggle installation and access restrictions independently. |
| Remove filter chip, Clear filters | Remove one constraint or reset filters together. Results update in place. |
| Sort | Choose Best match or Most popular as applicable, Newest or Name A–Z. The selected order is shown. |
| Try again on search failure | Retry ranking while keeping local results available. |
| Try again on catalog failure | Retry loading the catalog. The control is disabled while fetching. |
| Check your connected agents, Show all plugins | Leave an empty result set for My setup or an unfiltered catalog. |

## Bundles

| Action or input | What the user sees |
| --- | --- |
| Copy share link | Copy the current bundle URL. Recipients still need access. |
| Install 2 plugins, Install 1 remaining | Show how many visible members remain. Review the bundle contents together. Partial failures identify the affected members. |
| Installed, No accessible plugins | The completed state replaces Install. With zero accessible members, the control is disabled. Restricted members are counted separately. |
| Included plugin cards | Inspect or install individual plugins using the same card controls as search. |
| Browse all plugins | Leave an empty bundle for the catalog. |
| About this bundle | Expand or collapse bundle metadata. |

## Setup, installation and recovery

| Action or input | What the user sees |
| --- | --- |
| Connect my AI agents | Open the guide in place. An existing connection skips first setup automatically. |
| Update Agent Plugins | Show the helper update path when the installed version needs it. |
| Try again after a connection error | Recheck setup status and report the time or failure. |
| Install before first setup | Keep the intended plugin or bundle in the tab while connecting agents. Resume with the target in view. |
| Download Agent Plugins, Download update | Offer the Windows installer immediately and check availability in the background. Explain how to open it and show progress while waiting for the connection. |
| Download again | Retry the download. If the connection takes longer than 45 seconds, show how to find the file and check the account. |
| Try again when the installer is unavailable | Check again for a working installer and enable the download when available. |
| View my setup | Go to connected agents and installed plugins. |
| Review & install | Continue directly from setup to approval for the original target. |
| Install, Uninstall | Show the selected agents and known server addresses immediately. Reserve space for local commands and required settings while the helper verifies them. Longer details scroll above the buttons. Review this computer, agents, risks and required settings. Older helpers use the local window. |
| Install for Cursor, Uninstall plugin | If you confirm early, the decision goes through once the helper verifies the same details. Changes to the agents, permissions or settings require another look. Warnings stay visible. |
| Cancel, Escape or close the review | Cancel even after an early click until the helper starts applying the change. |
| Try again, Close, Done | Start a fresh review after a failure or dismiss the result. |
| Stop waiting | Stop tracking locally. An operation already running on the computer can still finish. |
| Try again after timeout | Request the action again. Late device reports can still update the page. |
| Refresh status | Check for a delayed device report and show the result. |
| Dismiss | Clear recovery instructions without issuing another device action. |

## Local setup and older helpers

| Action or input | What the user sees |
| --- | --- |
| Detected agent checkboxes | Review and change which agents receive plugins. Existing selections are used when available. |
| Scan again in the installer | Repeat detection. One agent needs no checkbox. If none are found, show instructions and let the user retry. |
| Connect Cursor, Connect 2 agents, Update Agent Plugins | The button follows the selection. With no selection it stays disabled. Progress and results identify the selected agents. |
| Review & install after connecting | Continue with the original request in the helper. |
| Install, Uninstall | Review the target locally, confirm once and see progress. Clean completions close automatically where the browser permits. Warnings stay visible. |
| Set up, Continue | Complete required fields for the plugin. Sensitive values are masked and handled on the computer. Missing fields block completion. |
| Try again, Return to the plugin | Retry a failed load or return to the original plugin to request a fresh review. Partial results identify remaining work. |
| Cancel | Decline the pending change and close or dismiss the window. |
| Finish, Done | Close the completed flow. The portal stays available. Next steps name connected agents and suggest a new chat or checking MCP settings when appropriate. |

## My setup

| Action or input | What the user sees |
| --- | --- |
| Manage next to the sync time | Open computer details and copy a support summary. Green indicates a recent report. Red indicates a delay of 35 minutes or more. |
| Reconnect, Repair | Review a targeted recovery step when sync is late or agent settings need attention. |
| Agent switches | Choose among detected agents. A single connected agent needs no switch. Skills in shared folders can also appear in other agents. Connector permission is separate. |
| Scan again in My setup | Watch the scan in place. The result shows which agents were found, added or lost, or that nothing changed. Only supported agents found on this computer are offered. |
| Browse plugins | Leave an empty installed list for Discover. |
| All agents | Filter when agents have different plugins. Shared skills can appear for multiple agents. |
| Installed plugin row | Expand in place. View plugin opens its catalog page. |
| Allow in, Remove from | Review a change to this connector’s access in one agent. |
| Copy prompt | Copy an example from the plugin listing or a suggested first task. |
| Uninstall | Review removal of a single plugin. |
| Uninstall Agent Plugins | In sync details, confirm removal of this computer’s managed plugins, local settings, automatic sync and helper. Personal files, environment variables and the marketplace account remain. |
| Restore | Return a hidden item to search and suggestions. The hidden list updates after saving. |

## Plugin details and access

| Action or input | What the user sees |
| --- | --- |
| Publisher in the heading or Details | Browse the catalog filtered to this publisher. |
| Install, Uninstall, Update Agent Plugins | Act on the current device. Other installations are identified separately. Revoked plugins explain removal and disable new installs. |
| Copy prompt | Copy a usage example, preferring the author's example. Installed plugins suggest trying it in a new chat in a connected agent. |
| Edit in Git, View exact revision | Open the source branch or pinned revision provided by the repository. |
| Get key | Open the provider's instructions separately so the plugin page stays available. |
| Check local settings | Open the helper for required settings on an installed plugin. Values stay local. |
| Preview server settings, Copy | Expand the read-only MCP JSON and copy it if needed. |
| Preview files | Load files for the selected version on demand. |
| Folder, file name | Expand or collapse directories and select a file. The preview shows the current path and renders Markdown, supported images or source. |
| Copy file content | Copy the text of the selected file. |
| Try again on the file list or file content | Retry just the failed request. Each button is disabled during its request. |
| Version history, version number | Expand releases and select a version. Selection opens the file preview and scrolls it into view. |
| Withdraw, Restore version | Change availability for a single release. The row shows withdrawn status and reports action errors. |
| Connect my AI agents, Manage my AI agents | Keep the current plugin ready for review during first setup. Once connected, go to My setup to change agents. |
| About this plugin | Expand access, metadata and permitted publishing controls. An Access link from Admin opens this section directly. |
| Edit access, retry loading access | Fetch the current rule before changes. A load failure offers a retry. |
| Inherit, Public, Role-restricted | Choose who may use the plugin. Private rules expose explicit grants. |
| Security group, team namespace, Add or Enter | Add each entry to the draft as a removable chip. |
| Remove group, Remove team | Take that grant out of the draft. Changes apply on save. |
| Save Access | Include a last typed entry even if Add was skipped. Preserve existing direct user grants. Show saving and either the updated rule or an error. |
| Cancel | Exit the editor without saving the draft. |
| Copy update prompt | Copy an owner task for updating this plugin. The usage example stays separate. |
| Detach from Git | Confirm the change to source management and show the result. |
| Revoke, Restore package | Explain the effect on installed copies when revoking. The current state determines the available action. |
| Delete Package | Confirm permanent removal. A failed request reports the error. |

## Publish

| Action or input | What the user sees |
| --- | --- |
| Ask Cursor, Ask your agent | Start with an instruction for the connected agent to prepare and publish an existing plugin. |
| Copy prompt, Copy again | Copy the instruction and show the next step. The prompt remains readable for manual copying. |
| Connect an agent | Open My setup if the user has no connected agent. |
| Manage teams, team owner | Open Teams for Git publishing or to find someone who can grant publishing rights. |
| Upload files | Choose existing content. Authors no longer have to write a skill into a browser form. |
| Choose folder | Keep relative paths for references and scripts. Review the file list before publishing. The folder picker rejects local environment files, Git history and dependencies. |
| Choose file | Select a SKILL.md file, ZIP archive or MCP JSON. The selection shows the file name or contents list and suggests an ID when possible. |
| Clear | Reset the selection, suggested ID and selection error. |
| Connect MCP server | Enter the HTTPS endpoint of a running service. More complex configurations can use a JSON upload. |
| Authentication | Choose Windows SSO, Entra ID, Bearer token or None. Only bearer authentication shows token instructions. |
| Variable name, Prompt for users, Link to get a key | Describe how each installer gets their own credential. Publishers enter a variable name and optional instructions. |
| Publish as | Choose a permitted personal or team namespace. Default to the personal namespace when available. |
| Plugin ID | Validate the slug and preview the full ID. A match shows the existing plugin and version. |
| Existing plugin link | Inspect the current release before publishing an update. |
| Who can use it? | Keep current access on updates or choose a publisher default, a private audience or the company. |
| Additional security groups | Enter comma-separated grants for a private release. Existing grants are retained. |
| Release notes | Describe the change for the new release. |
| Listing details and version | Expand optional Display name, Tags, Short description and Version. An empty version uses automatic versioning. |
| Publish plugin, Publish new version | Lock the form while submitting. Validation errors stay with the form. Report review requirements and warnings. On success, open the plugin. If access fails after publication, identify the saved release so the user can fix access without republishing. |

## Teams and automation

| Action or input | What the user sees |
| --- | --- |
| Team name, Manage team | Open the team's roles and owner tools. |
| New team | Open the creation dialog. |
| Team ID, Display name, Default package visibility | Validate the 2–16 character ID. The name is optional. Choose public or role-restricted access. |
| Create team, Cancel | Submit once and show the result, or close the dialog without creating a team. |
| Try again | Reload the directory after a failed request. |
| Browse team plugins | Open the catalog filtered to the team. |
| Public default, Role-restricted default | Owners change the team default directly while keeping grants. The result is reported. |
| Groups, Members, Git & CI Bindings, Tokens | Switch sections. Counts summarize the lists. Repository and token controls are available to owners. |
| Security group or Account, Role | Enter the group or individual and choose Member, Publisher or Owner. |
| Edit role for a group or member | Load the existing identifier and role into the form. |
| Link group, Add member, Update role | The form recognizes existing assignments and disables unchanged roles. The list reflects the new assignment and failed requests show an error. |
| Remove group, Remove member | Confirm the named assignment, then report removal or failure. |
| Repository URL, Protected ref, Source root | Identify the repository, allowed branch or ref and plugin directory for CI. |
| New items | Choose Team-private, Inherit team or Public for new content. |
| Register | Save the repository rule and update the list, or show the server's error. |
| Revoke binding | Confirm the affected binding and remove it from available token choices. |
| Token Name, Scope | Name the automation and choose Read-only by default or Publish. |
| Pin to CI binding | For Publish, select an active binding or allow any binding in the team. |
| Create read token, Create publish token | Show progress and a one-time result. Creating another token stays disabled until this one is dismissed. |
| Copy API token, Show, select token text | Copy directly or expand the masked prefix to select the value manually if clipboard access fails. |
| Done | Hide the one-time value and enable another creation. Only the prefix remains in the table. |
| Revoke token | Confirm the impact on dependent jobs. The table marks the token revoked and any open value disappears. |
| Refresh tokens, Refresh repositories | Retry the failed list and show the time or remaining error. |

## Administration

| Action or input | What the user sees |
| --- | --- |
| Return to Discover | Users without admin rights can leave the access message. |
| Refresh | Show Checking, disable duplicate clicks, then report the time even when results are unchanged. Name any failed requests among adoption, reviews, plugins, audit, teams and taxonomy. |
| Adoption, Reviews, Teams, Taxonomy, Plugins & audit | Switch between dashboard sections. Counts show outstanding work where applicable. |
| Top plugin title | Inspect that plugin from the adoption report. |
| Review title, Inspect package | Open the plugin for closer review. The queue identifies the submitted version and any live version. |
| Review note | Add context. Rejection requires a reason. |
| Approve, Reject | Show the pending decision, then report the plugin and version or explain the error. |
| Team name | Open the team from the verification list. |
| Verify team, Revoke verification | Change team verification status and report the result. |
| System ID, Display name, Aliases, Owning team, Approved AD groups | Enter taxonomy metadata. Aliases and groups accept multiple entries. |
| Add system | Submit a new taxonomy entry and update the list. Errors stay visible. |
| Edit system | Prefill the fields and lock the system ID. |
| Save changes, Cancel | Update the selected system or clear the editing state. |
| Delete system | Confirm the named system and report success or failure. |
| Filter catalog packages | Update the governance table after a brief typing pause. The audit history is read-only. |
| Package title | Open the full plugin detail page. |
| Promote to Official, Remove Official | Apply or remove an override. Native official packages show their status without an override action. |
| Revoke, Restore | Change package availability with feedback. A pending request disables the action. |
| Access | Open and scroll to the plugin's access rules in one step. |

## Verification and limits

The inventory comes from inspecting the portal and helper controls. Browser checks exercised navigation, quick search, folder and MCP publishing, file and version previews, access changes, hiding and restoring, team roles, token creation and revocation, taxonomy changes, and partial refresh failures. The list also covers permission-dependent and external actions that were inspected in code.

The portal estimates the local device from reported platform and recent activity. Two similar computers can be ambiguous. The helper checks the device name before accepting a review. The status indicator reflects sync reports every 15 minutes. It cannot tell whether an AI agent is open. External repositories and key providers require verification in their target environment.
