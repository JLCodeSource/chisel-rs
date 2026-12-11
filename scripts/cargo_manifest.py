"""Reading a parsed Cargo.toml, shared by scripts/risk-tier and the publishing tests."""

KINDS = ("dependencies", "dev-dependencies", "build-dependencies")


def dependency_tables(manifest):
    """(table name, its dependencies) of every dependency table, the per-target ones included."""
    for kind in KINDS:
        yield kind, manifest.get(kind, {})
    for target, tables in manifest.get("target", {}).items():
        for kind in KINDS:
            yield f"target.{target}.{kind}", tables.get(kind, {})
