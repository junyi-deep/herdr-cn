# Run from the repository root with just -f cn.just <recipe>.
set windows-shell := ["cmd.exe", "/D", "/C"]
python := if os() == "windows" { "py -3" } else { "python3" }

default:
    @just --justfile cn.just --list

# Build the local app and report helper with one Cargo target directory.
build:
    {{python}} packaging/local.py build

# Use an isolated dev profile. Never replace a daily installation.
dev:
    {{python}} packaging/local.py dev

# Exercise the same staged executables without opening an interactive window.
dev-check:
    {{python}} packaging/local.py dev --prepare-only

# Quick feedback only. This is never sufficient for a release.
test-fast:
    {{python}} packaging/local.py test-fast

# Full regression suite, including every gate from the original just test.
test:
    {{python}} packaging/local.py test

# Use on memory-constrained machines and for timing comparisons.
test-serial:
    {{python}} packaging/local.py test --serial

# Validate the release candidate, including a disposable upstream check.
release-check:
    {{python}} packaging/publish.py check

# Commit staged files on main, push, await both platforms, tag, publish and verify.
release:
    {{python}} packaging/publish.py release

# Read-only check of the public release matching the checked-out commit.
verify-release:
    {{python}} packaging/publish.py verify
