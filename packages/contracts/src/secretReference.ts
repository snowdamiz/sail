import * as Schema from "effect/Schema";

import { TrimmedNonEmptyString } from "./baseSchemas.ts";

// Separate module avoids an import cycle between settings and provider instance contracts.
// Final once shipped: older builds drop entries whose key fails here, and erase them on their next save.
// Unlike provider slugs it may start with a digit, so a provider named "1Password" fits.
export const SecretProviderSlug = TrimmedNonEmptyString.check(
  Schema.isMaxLength(64),
  Schema.isPattern(/^[a-zA-Z0-9][a-zA-Z0-9_-]*$/),
);

export const SecretProviderId = SecretProviderSlug.pipe(Schema.brand("SecretProviderId"));
export type SecretProviderId = typeof SecretProviderId.Type;

const CREDENTIAL_ENV_VAR_PATTERN = /^[A-Za-z_][A-Za-z0-9_]*$/;

const BLOCKED_CREDENTIAL_ENV_VARS = new Set([
  "PATH",
  "HOME",
  "USER",
  "LOGNAME",
  "SHELL",
  "TERM",
  "TMPDIR",
  "TEMP",
  "TMP",
  "PWD",
  "OLDPWD",
  "SHLVL",
  "IFS",
  "ENV",
  "BASH_ENV",
  "ZDOTDIR",
  "ELECTRON_RUN_AS_NODE",
  "NODE_OPTIONS",
  "NODE_EXTRA_CA_CERTS",
  "LD_PRELOAD",
  "LD_LIBRARY_PATH",
  "DYLD_INSERT_LIBRARIES",
  "DYLD_LIBRARY_PATH",
  "DYLD_FRAMEWORK_PATH",
  "SSLKEYLOGFILE",
  "GIT_SSH_COMMAND",
  "GIT_ASKPASS",
  "SSH_ASKPASS",
]);

/** True when `name` is a valid credential environment variable that Sail will inject into sessions. */
export function isAllowedCredentialEnvVar(name: string): boolean {
  if (name.length === 0 || name.length > 128 || !CREDENTIAL_ENV_VAR_PATTERN.test(name)) {
    return false;
  }
  const upper = name.toUpperCase();
  if (BLOCKED_CREDENTIAL_ENV_VARS.has(upper)) return false;
  if (
    upper.startsWith("SAIL_") ||
    upper.startsWith("T3CODE_") ||
    upper.startsWith("DYLD_") ||
    upper.startsWith("LD_")
  ) {
    return false;
  }
  return true;
}

export const ProjectCredentialEnvVar = TrimmedNonEmptyString.check(
  Schema.isMaxLength(128),
  Schema.isPattern(CREDENTIAL_ENV_VAR_PATTERN),
);
export type ProjectCredentialEnvVar = typeof ProjectCredentialEnvVar.Type;

// Provider-specific syntax is the secret provider driver's to check.
export const SecretReferencePath = TrimmedNonEmptyString.check(
  Schema.isMaxLength(1024),
  Schema.isPattern(/^[^\r\n]+$/),
);

/** Points at a secret held by a configured secret provider; the secret itself is never stored. */
export const SecretReference = Schema.Struct({
  provider: SecretProviderId,
  reference: SecretReferencePath,
});
export type SecretReference = typeof SecretReference.Type;
