/* Legacy route redirects using TanStack Router Navigate. */

import { Navigate } from "@tanstack/react-router";
import type { ReactElement } from "react";

function RedirectToSkills(): ReactElement {
  return <Navigate replace to="/skills" />;
}

function RedirectToLibrary(): ReactElement {
  return <Navigate replace to="/library" />;
}

function RedirectToGettingStarted(): ReactElement {
  return <Navigate replace to="/help/$topic" params={{ topic: "getting-started" }} />;
}

function RedirectToManifest(): ReactElement {
  return <Navigate replace to="/help/$topic" params={{ topic: "manifest" }} />;
}

export { RedirectToGettingStarted, RedirectToLibrary, RedirectToManifest, RedirectToSkills };
