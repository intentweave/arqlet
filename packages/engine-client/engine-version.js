// The engine version that snapshot records carry (`engineVersion` of an exported snapshot, the META of a binary record) and
// that every operation taking a snapshot demands exactly (#1130). It is `ENGINE_VERSION` of `crates/model`, not the package
// version: it stays when a release leaves the default output as it was. Keep it equal to that constant (engine-version.test.mjs
// and tools/release-check.mjs compare them).
export const engineVersion = '0.21.0';
