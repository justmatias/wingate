from importlib.metadata import requires


def test_package_has_no_runtime_dependencies_when_installed() -> None:
    assert not requires("wingate")
