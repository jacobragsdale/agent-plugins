import { Component, input } from "@angular/core";
import { RouterLink, RouterLinkActive } from "@angular/router";
import { pipelineSnippet } from "../pipelines";

/** Getting started for everyone, then the technical reference: the command line, the manifest, and CI. */
@Component({ selector: "app-help", imports: [RouterLink, RouterLinkActive], templateUrl: "./help.html", styleUrl: "./help.scss" })
export class HelpPage {
  public readonly topic = input.required<string>();

  /** The GitHub Actions pipeline for an example team, pointed at this marketplace. */
  protected readonly example = pipelineSnippet("github-actions", { namespace: "my-team", marketplace: location.origin });
}
