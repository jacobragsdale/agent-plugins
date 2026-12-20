/* Sign-in adapter: Windows authentication in production (via /api/v2/auth/token), and fakeSignIn in vp dev
 * and tests. Production builds strip fakeSignIn. */

import { fakeSignIn, windowsSignIn } from "@basis/ui";
import type { SignIn } from "@basis/ui";

/** PORT: point to the firm's Windows token endpoint and adjust claims if using a central issuer instead of
 * the marketplace server's /api/v2/auth/token. */
const tokenUrl = "/api/v2/auth/token";

const signIn: SignIn =
  import.meta.env.DEV || import.meta.env.MODE === "fixtures"
    ? fakeSignIn({ user: { id: String.raw`CONTOSO\alice`, name: "Alice (Dev)", roles: [] } })
    : windowsSignIn({ tokenUrl });

export { signIn };
