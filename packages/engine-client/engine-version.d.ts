/**
 * The engine version that snapshot records carry (`engineVersion` of an exported snapshot) and that every operation taking a
 * snapshot demands exactly: a record of another engine version is refused. It is not the package version: a release that
 * leaves the default output as it was keeps it (the changelog says "Engine version: unchanged"). The name is kept across
 * releases. Compare it with the `engineVersion` of a stored record before an upgrade.
 */
export const engineVersion: string;
