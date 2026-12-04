"""Importing one of the extensionless scripts (scripts/yanked-check, scripts/publish-crates)
as a module, so its tests can call its functions with fakes rather than only run it."""

import importlib.machinery
import importlib.util


def load_script(path):
    """The script at `path` as a module, named after it (`yanked-check` -> `yanked_check`)."""
    name = path.name.replace("-", "_")
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(module)
    return module
