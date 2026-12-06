import type { AppState, BundleState } from "../ipc/schemas";
import { isInstalled } from "./marketplace";

/** A bundle with the label its section gives it, such as a team's starter kit. */
export type LabeledBundle = Readonly<{ bundle: BundleState; label: string | null }>;

/** The person's team starter kits that this window lists, each once, labelled with the team. */
export function starterKitBundles(state: AppState): readonly LabeledBundle[] {
  const seen = new Set<string>();
  return state.starterKits.flatMap((kit) => {
    const bundle = state.bundles.find((candidate) => candidate.id === kit.bundle);
    if (bundle === undefined || seen.has(bundle.id)) {
      return [];
    }
    seen.add(bundle.id);
    return [{ bundle, label: `Starter kit · ${kit.teamName ?? kit.namespace}` }];
  });
}

/**
 * What a first run offers above the tabs: the onboarding bundle, then the
 * person's starter kits. Only while nothing is installed, since afterwards
 * they are one click away in Bundles; empty when there is nothing to offer.
 */
export function onboardingOffer(state: AppState): readonly LabeledBundle[] {
  if (state.items.some((item) => isInstalled(item.status))) {
    return [];
  }
  const onboarding = state.bundles.find((bundle) => bundle.id === state.onboardingBundle);
  const kits = starterKitBundles(state).filter((kit) => kit.bundle.id !== onboarding?.id);
  return onboarding === undefined ? kits : [{ bundle: onboarding, label: "Recommended to start" }, ...kits];
}
