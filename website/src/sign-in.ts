/* Sign-in adapter: Windows authentication in production (via /api/v2/auth/token), and fakeSignIn in vp dev,
 * tests, and fixture builds. The bundler strips fakeSignIn from production builds (verified by `vp run verify`). */

import { fakeSignIn, windowsSignIn } from "@basis/ui";
import type { SignIn } from "@basis/ui";

/** PORT: point to the firm's Windows token endpoint and adjust claims if using a central issuer instead of
 * the marketplace server's /api/v2/auth/token. */
const tokenUrl = "/api/v2/auth/token";

const signIn: SignIn =
  import.meta.env.DEV || import.meta.env.MODE === "fixtures"
    ? fakeSignIn({ user: { id: String.raw`TEST\jacob`, name: "Jacob (Dev)", roles: [] } })
    : windowsSignIn({ tokenUrl });

export { signIn };
