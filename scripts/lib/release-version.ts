export const RELEASE_VERSION_PATTERN =
  /^\d+\.\d+\.\d+(?:-(?:(?:nightly|preview)\.\d{8}\.\d+|pr\.\d+\.\d+|lane\.[a-zA-Z0-9]+(?:[.-][a-zA-Z0-9]+)*))?$/;

export function isSafeReleaseAssetName(name: string): boolean {
  return (
    name.length > 0 &&
    name !== "." &&
    name !== ".." &&
    !name.includes("/") &&
    !name.includes("\\") &&
    !name.includes("\0")
  );
}
