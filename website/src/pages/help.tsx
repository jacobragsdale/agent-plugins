/* Help documentation page (/help/$topic): unboxed editorial prose, ruled sticky nav, and labelled Copy Markdown. */

import { CopyButton, Page, TextLink } from "@basis/ui";
import { Markdown } from "@basis/ui/markdown";
import { Link, useParams } from "@tanstack/react-router";
import type { ReactElement } from "react";

import { findHelpTopic, helpTopics } from "./help-content.ts";

const loadMermaid = async (): Promise<unknown> => import("mermaid");

function HelpPage(): ReactElement {
  const { topic } = useParams({ strict: false });
  const active = findHelpTopic(typeof topic === "string" ? topic : undefined);

  return (
    <Page
      eyebrow="Documentation"
      title={active.title}
      breadcrumb={active.title}
      description={active.summary}
      actions={
        <CopyButton
          value={active.markdown}
          label="Copy Markdown guide"
          text="Copy Markdown"
          variant="outline"
          size="sm"
        />
      }
    >
      <div className="grid grid-cols-1 gap-8 lg:grid-cols-5">
        <nav
          aria-label="Help topics"
          className="flex flex-col self-start border-s border-border lg:sticky lg:top-0"
        >
          {helpTopics.map((entry) => {
            const current = entry.id === active.id;
            return (
              <div
                key={entry.id}
                className={
                  current
                    ? "-ms-px border-s-2 border-primary-rule py-1 ps-3"
                    : "-ms-px border-s-2 border-transparent py-1 ps-3"
                }
              >
                <TextLink
                  variant="quiet"
                  render={<Link to="/help/$topic" params={{ topic: entry.id }} />}
                  aria-current={current ? "page" : undefined}
                >
                  {entry.title}
                </TextLink>
              </div>
            );
          })}
        </nav>
        <article className="lg:col-span-4">
          <Markdown
            content={active.markdown}
            anchors
            headingStart="h2"
            leadingTitle="hide"
            diagrams={loadMermaid}
            linkProtocols={["http:", "https:", "mailto:", "agent-plugins:"]}
          />
        </article>
      </div>
    </Page>
  );
}

export { HelpPage };
