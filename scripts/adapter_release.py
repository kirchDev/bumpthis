"""Publish an adapter image selected by a verified managed release."""

import json
import re
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import tomllib

from release_binary import validate_tag
from release_image import IMAGE, Ghcr, build_index, content_digest, platforms, publish
from release_report import git, release_tags


def component_name(adapter):
    if not re.fullmatch(r"[a-z][a-z0-9-]*", adapter):
        raise ValueError("Invalid adapter name")
    return f"bumpthis-{adapter}"


def select(adapter, report):
    component = component_name(adapter)
    commit, tags = release_tags(report)
    prefix = f"{component}-v"
    candidates = [tag for tag in tags if tag.startswith(prefix)]
    if not candidates:
        return
    if git("rev-parse", "HEAD") != commit:
        raise ValueError("Check out the verified release commit before building the plugin")
    plugin = tomllib.loads(git("show", f"{commit}:{adapter}/pyproject.toml"))["project"]
    cli = tomllib.loads(git("show", f"{commit}:crates/cli/Cargo.toml"))["package"]
    version = plugin["version"]
    cli_tag = validate_tag(f"v{cli['version']}")
    validate_tag(f"v{version}")
    if (plugin["name"] != component or cli["name"] != "bumpthis" or candidates != [prefix + version]
            or max(len(version), len(cli_tag) - 1) > 128):
        raise ValueError("Release tags must match the reviewed manifests and fit OCI tags")
    plugin_ref = f"refs/tags/{candidates[0]}"
    cli_ref = f"refs/tags/{cli_tag}"
    if (git("cat-file", "-t", plugin_ref) != "tag"
            or git("rev-parse", plugin_ref + "^{commit}") != commit
            or git("cat-file", "-t", cli_ref) != "tag"):
        raise ValueError("Expected annotated release tags at the reviewed revisions")
    subprocess.run(["git", "merge-base", "--is-ancestor", cli_ref + "^{commit}", commit], check=True)
    released_cli = tomllib.loads(git("show", f"{cli_ref}:crates/cli/Cargo.toml"))["package"]
    if (released_cli["name"], released_cli["version"]) != ("bumpthis", cli["version"]):
        raise ValueError("The pinned CLI tag does not match its release manifest")
    return version, cli_tag, commit


def publish_image(adapter, version, cli_tag, commit, source, cli_registry, registry):
    cli_version = cli_tag[1:]
    cli_image_tag = cli_version.replace("+", "_")
    raw = cli_registry.inspect(cli_image_tag)
    if raw is None:
        raise ValueError(f"Missing released CLI image {IMAGE}:{cli_image_tag}")
    platforms(raw, cli_version)
    base = content_digest(raw)
    image = f"{IMAGE}-{adapter}"
    labels = {
        "org.opencontainers.image.version": version,
        "org.opencontainers.image.revision": commit,
        "io.kirchdev.bumpthis.cli-tag": cli_tag,
        "io.kirchdev.bumpthis.cli-index": base,
    }

    def verify(arch, child):
        config = json.loads(subprocess.check_output([
            "skopeo", "inspect", "--config", f"docker://{image}@{child}",
        ]))
        if (config["os"] != "linux" or config["architecture"] != arch
                or any(config["config"]["Labels"].get(k) != v for k, v in labels.items())):
            raise ValueError(f"{image}@{child} does not match the reviewed linux/{arch} release")

    with tempfile.TemporaryDirectory() as metadata:
        def build():
            return build_index(Path(metadata), version, image=image, context=source,
                               dockerfile=source / adapter / "Dockerfile", build_args=[
                "--build-arg", f"CLI_IMAGE_REF={IMAGE}@{base}",
                "--build-arg", f"CLI_IMAGE_TAG={cli_image_tag}",
                "--build-arg", f"CLI_RELEASE_TAG={cli_tag}",
                "--build-arg", f"ADAPTER_VERSION={version}",
                "--build-arg", f"RELEASE_COMMIT={commit}",
                "--build-arg", f"CLI_INDEX_DIGEST={base}",
            ])
        return publish(registry, version, build, verify)


def main():
    if len(sys.argv) != 3 or sys.argv[1] not in ("select", "publish"):
        sys.exit("Usage: adapter_release.py {select|publish} <adapter> < release.json")
    operation, adapter = sys.argv[1:]
    selected = select(adapter, json.load(sys.stdin))
    if selected is None:
        return
    version, cli_tag, commit = selected
    if operation == "select":
        print(f"adapter-version={version}\ncli-tag={cli_tag}")
        print(f"adapter-tag={component_name(adapter)}-v{version}\nrelease-commit={commit}")
        return
    # Export only files from the verified commit, including on an older retry.
    with tempfile.TemporaryDirectory() as tmp:
        source = Path(tmp) / "source"
        archive = Path(tmp) / "source.tar"
        subprocess.run(["git", "archive", "-o", archive, commit], check=True)
        with tarfile.open(archive) as tar:
            tar.extractall(source, filter="data")
        image = f"{IMAGE}-{adapter}"
        digest = publish_image(adapter, version, cli_tag, commit, source, Ghcr(), Ghcr(image))
        print(f"{image}:{version.replace('+', '_')} verified at {digest}")


if __name__ == "__main__":
    main()
