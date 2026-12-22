// The portal approves the exact preview bytes received from the helper.
import { readFileSync } from "node:fs";
import { webcrypto } from "node:crypto";
const [hex, preview, decision] = JSON.parse(readFileSync(0, "utf8"));
const iv = webcrypto.getRandomValues(new Uint8Array(12));
const key = await webcrypto.subtle.importKey("raw", Buffer.from(hex, "hex"), "AES-GCM", false, [
  "encrypt",
]);
const encrypted = await webcrypto.subtle.encrypt(
  { name: "AES-GCM", iv, additionalData: Buffer.from(preview) },
  key,
  Buffer.from(JSON.stringify(decision)),
);
console.log(Buffer.concat([iv, Buffer.from(encrypted)]).toString("hex"));
