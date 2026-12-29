#!/usr/bin/env bash
# Fail-closed provenance and reproducibility check for the files in $OUT.
set -euo pipefail
: "${OUT:?set OUT to the directory filled by ci/package.sh}"
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
fail() {
	echo "verify-package: $*" >&2
	exit 1
}
sha256() {
	if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi
}

# 1. OUT holds exactly the package, the binary, the toolchain record and the sums,
#    every one of them a regular file.
if [ -n "$(find "$OUT" -mindepth 1 ! -type f -print -quit)" ]; then
	fail "$OUT holds a directory, symlink or special file"
fi
read -r name version < <(cargo metadata --locked --no-deps --format-version 1 |
	python3 -c 'import json,sys; p=json.load(sys.stdin)["packages"][0]; print(p["name"], p["version"])')
crate="$name-$version.crate"
want=$(printf '%s\n' "$crate" "$name" toolchain.txt SHA256SUMS | sort)
have=$(ls -A "$OUT" | sort)
[ "$want" = "$have" ] || fail "unexpected files in OUT: $(echo "$have" | tr '\n' ' ')"

# 2. SHA256SUMS matches every file and covers exactly the other files.
(cd "$OUT" && sha256 -c SHA256SUMS >/dev/null) || fail "SHA256SUMS does not match"
listed=$(awk '{print $NF}' "$OUT/SHA256SUMS" | sort)
[ "$listed" = "$(printf '%s\n' "$crate" "$name" toolchain.txt | sort)" ] || fail "SHA256SUMS lists the wrong files"
[ -s "$OUT/toolchain.txt" ] || fail "toolchain.txt is empty"
rustc -Vv | cmp -s - "$OUT/toolchain.txt" || fail "toolchain.txt is not the running rustc"
[ -x "$OUT/$name" ] || fail "$name is not executable"
"$OUT/$name" --help >/dev/null || fail "$name --help failed"

# 3. Packaging again from this checkout yields the same bytes.
digest=$(sha256 "$OUT/$crate" | awk '{print $1}')
rm -f "target/package/$crate"
cargo package --locked
[ "$digest" = "$(sha256 "target/package/$crate" | awk '{print $1}')" ] || fail "$crate is not reproducible"

# 4. The crate carries only the allowlisted files, this commit and this checkout.
list="${TMPDIR:-/tmp}/exitd-package-list.$$"
cargo package --locked --list >"$list"
python3 - "$OUT/$crate" "$list" "$(git rev-parse HEAD)" <<'EOF'
import json, pathlib, sys, tarfile
crate, listing, head = sys.argv[1:4]
root = pathlib.Path.cwd()
fail = lambda msg: sys.exit(f"verify-package: {msg}")
allowed = {"Cargo.toml", "Cargo.toml.orig", "Cargo.lock", ".cargo_vcs_info.json", "LICENSE", "README.md"}
# crate file -> checkout file; Cargo.toml.orig is the unnormalised manifest.
required = {"Cargo.lock": "Cargo.lock", "Cargo.toml.orig": "Cargo.toml", "LICENSE": "LICENSE",
            "README.md": "README.md", "src/lib.rs": "src/lib.rs", "src/main.rs": "src/main.rs",
            "tests/local.rs": "tests/local.rs", "tests/schedule.rs": "tests/schedule.rs"}
expected = sorted(pathlib.Path(listing).read_text().split())
prefix = pathlib.Path(crate).name[:-len(".crate")] + "/"
with tarfile.open(crate) as tar:
    names = []
    for m in tar.getmembers():
        if not m.isfile() or not m.name.startswith(prefix):
            fail(f"unexpected tar entry {m.name}")
        names.append(m.name[len(prefix):])
    if sorted(names) != expected:
        fail(f"crate files differ from cargo package --list: {sorted(names)}")
    for n in names:
        if n not in allowed and not n.startswith(("src/", "tests/")):
            fail(f"file outside the package allowlist: {n}")
    if ".cargo_vcs_info.json" not in names:
        fail("no .cargo_vcs_info.json; packaged outside a clean git checkout")
    for n, src in required.items():
        if n not in names:
            fail(f"{n} missing from crate")
        if tar.extractfile(prefix + n).read() != (root / src).read_bytes():
            fail(f"{n} differs from the checkout")
    vcs = json.load(tar.extractfile(prefix + ".cargo_vcs_info.json"))
    if vcs.get("git", {}).get("sha1") != head or vcs.get("path_in_vcs") != "":
        fail(f"crate records {vcs}, expected commit {head}")
if not (root / "LICENSE").read_bytes().startswith(b"MIT License"):
    fail("LICENSE is not MIT")
if b'license = "MIT"' not in (root / "Cargo.toml").read_bytes():
    fail("manifest license is not MIT")
print(f"verify-package: {pathlib.Path(crate).name} from {head[:12]} verified")
EOF
rm -f "$list"
