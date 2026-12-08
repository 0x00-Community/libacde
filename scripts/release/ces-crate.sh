#!/usr/bin/env bash
# Package, and with `publish` publish, the libacde CES crate for a v<version> tag on ces.
#   ces-crate.sh check TAG    stage and verify the crate, publish nothing
#   ces-crate.sh publish TAG  stage it without building, publish it (CARGO_REGISTRY_TOKEN) and check crates.io
# The crate is built from a staging directory: the tagged tree with ces/Cargo.toml and ces/Cargo.lock as its manifest
# and lock, and the tagged commit as [package.metadata.ces] source-commit.
set -euo pipefail
fail() { echo "libacde CES release: $*" >&2; exit 1; }

mode=${1:-}
tag=${2:-}
[[ $mode == check || $mode == publish ]] || fail 'usage: ces-crate.sh check|publish TAG'
[[ $tag =~ ^v([0-9]+\.[0-9]+\.[0-9]+-ces\.[1-9][0-9]*)$ ]] || fail "invalid CES tag $tag"
version=${BASH_REMATCH[1]}
registry='registry+https://github.com/rust-lang/crates.io-index'

sha=$(git rev-parse HEAD)
[[ $sha == "$(git rev-parse "refs/tags/$tag^{commit}")" ]] || fail 'checkout does not match the tag'
[[ $(git cat-file -t "refs/tags/$tag") == tag ]] || fail "$tag must be an annotated tag"
git merge-base --is-ancestor "$sha" refs/remotes/origin/ces || fail 'tag is not on ces'

# the release manifest and lock name this version, and leave source-commit for this script
[[ $(awk '/^\[package\]$/{p=1; next} /^\[/{p=0} p && /^version = /{print; exit}' ces/Cargo.toml) == "version = \"$version\"" ]] ||
  fail "the tag $tag must match the version in ces/Cargo.toml"
grep -qx 'source-commit = ""' ces/Cargo.toml || fail 'ces/Cargo.toml must leave source-commit empty'
[[ $(awk '/^name = "libacde"$/{getline; print}' ces/Cargo.lock) == "version = \"$version\"" ]] ||
  fail "ces/Cargo.lock must lock libacde $version"

# the staging directory: the tagged tree with the release manifest and lock, and only the files the crate ships
stage="${RUNNER_TEMP:-$(mktemp -d)}/libacde-ces-stage"
rm -rf "$stage"
mkdir -p "$stage"
git archive "$sha" | tar -x -C "$stage"
cp ces/Cargo.toml ces/Cargo.lock "$stage/"
sed -i.orig "s/^source-commit = \"\"\$/source-commit = \"$sha\"/" "$stage/Cargo.toml"
rm "$stage/Cargo.toml.orig"
manifest=$(cargo metadata --no-deps --format-version 1 --manifest-path "$stage/Cargo.toml")
jq -e --arg v "$version" --arg sha "$sha" '.packages[0]
  | .name == "libacde" and .version == $v and .metadata.ces["source-commit"] == $sha' <<< "$manifest" >/dev/null ||
  fail "the tag $tag must match the version in ces/Cargo.toml"

# every dependency matches the root manifest's; only its git and path dependencies become registry releases
shape='[.packages[] | select(.name == "libacde")][0]
  | {features, deps: [.dependencies[] | {name: (.rename // .name), kind, target, req, source,
      features: (.features | sort), optional, default: .uses_default_features}] | sort_by(.name, .kind, .target)}'
root=$(cargo metadata --no-deps --format-version 1 | jq "$shape")
release=$(jq "$shape" <<< "$manifest")
jq -n -e --argjson root "$root" --argjson release "$release" --arg registry "$registry" '
  def norm($local): .deps | map(if $local[.name] then .req = "local" | .source = "local" else . end);
  ([$root.deps[] | select(.source != $registry) | {key: .name, value: true}] | from_entries) as $local
  | ($release.deps | all(.source == $registry))
    and $root.features == $release.features
    and ($root | norm($local)) == ($release | norm($local))' >/dev/null ||
  fail 'ces/Cargo.toml and Cargo.toml disagree on dependencies or features'

(
  cd "$stage"
  cargo package --list --locked > "$stage.files"
  find . -type f | sed 's|^\./||' | sort | grep -vxF -f "$stage.files" | grep -vxE 'Cargo.toml|Cargo.lock|README.md' |
    while IFS= read -r file; do rm -f -- "$file"; done
  find . -type d -empty -delete
)
if grep -Ei '(^|/)(\.env|[^/]+\.(pem|key)|target|node_modules|\.git)(/|$)' "$stage.files"; then
  fail 'unexpected files in the crate'
fi
for file in LICENSE README.md acde-api/src/index.d.ts; do
  grep -qx "$file" "$stage.files" || fail "the crate lacks $file"
done

# package; `check` also builds it (the build bundles js/ with bun), `publish` relies on that check of the same commit
verify=()
[[ $mode == check ]] || verify=(--no-verify)
cargo package --locked ${verify[@]+"${verify[@]}"} --manifest-path "$stage/Cargo.toml"
crate="${CARGO_TARGET_DIR:-$stage/target}/package/libacde-$version.crate"
expected=$(sha256sum "$crate" | cut -d' ' -f1)
echo "Packaged libacde $version at $sha ($expected)"
[[ $mode == publish ]] || exit 0

index() {
  curl -fsSL --retry 3 --connect-timeout 10 https://index.crates.io/li/ba/libacde |
    jq -sr --arg v "$version" '.[] | select(.vers == $v)
      | if .yanked then error("libacde \($v) is yanked") else .cksum end'
}
registered=$(index)
if [[ -z $registered ]]; then
  [[ -n ${CARGO_REGISTRY_TOKEN:-} ]] || fail 'no crates.io token'
  cargo publish --locked --no-verify --manifest-path "$stage/Cargo.toml"
  for _ in {1..20}; do
    registered=$(index)
    [[ -n $registered ]] && break
    sleep 15
  done
fi
[[ $registered == "$expected" ]] ||
  fail "crates.io has libacde $version as ${registered:-nothing}, the tagged crate is $expected"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
curl -fsSL --retry 3 --connect-timeout 10 -o "$scratch/libacde.crate" \
  "https://static.crates.io/crates/libacde/libacde-$version.crate"
[[ $(sha256sum "$scratch/libacde.crate" | cut -d' ' -f1) == "$expected" ]] || fail 'the crates.io download differs'
tar -xOzf "$scratch/libacde.crate" "libacde-$version/Cargo.toml" | grep -qx "source-commit = \"$sha\"" ||
  fail "the published crate does not name $sha"
echo "Verified crates.io libacde $version at $sha ($expected)"
