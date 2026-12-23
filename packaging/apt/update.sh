#!/bin/sh
# Signs the packages in a release folder and adds them to the apt repository, which is the gh-pages branch.
# Commits there, but publishes nothing: pushing is up to you.
# usage: update.sh RELEASE_FOLDER KEY
set -eu
cd "$(dirname "$0")/../.."
release=$1 key=$2 site=target/pages here=packaging/apt

[ -f "$release/SHA256SUMS" ] || { echo "Run 'make release' first."; exit 1; }
(cd "$release" && sha256sum --check --quiet SHA256SUMS)
gpg --local-user "$key" --armor --detach-sign --yes "$release/SHA256SUMS"

if [ ! -e "$site/.git" ]; then
    git worktree prune
    if git show-ref --quiet refs/heads/gh-pages; then
        git worktree add "$site" gh-pages
    elif git show-ref --quiet refs/remotes/origin/gh-pages; then
        git worktree add -b gh-pages "$site" origin/gh-pages
    else
        git worktree add --orphan -b gh-pages "$site"
    fi
fi

mkdir -p target/apt
sed "s/@KEY@/$key/" $here/distributions > target/apt/distributions
# Its own notes stay out of the site. If they are lost, the site simply lists the packages added from then on.
reprepro --confdir "$PWD/target/apt" --dbdir "$PWD/target/apt/db" --outdir "$PWD/$site" \
    includedeb stable "$release"/*.deb
gpg --export "$key" > "$site/cmdspace-archive-keyring.pgp"
cp $here/index.html $here/cmdspace.sources "$site/"
touch "$site/.nojekyll"

git -C "$site" add --all
git -C "$site" commit --quiet -m "Publish $(basename "$release" | sed "s/release-//")"
echo "Ready. Publish it with: git push origin gh-pages"
