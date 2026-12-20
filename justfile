set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

default:
    @just --list

build:
    cargo build --locked --manifest-path crates/herdr-cn-runtime/Cargo.toml --target-dir target --bin herdr-cn-report
    cargo build --locked -p herdr-app

test:
    python3 packaging/test_upstream.py
    bun install --frozen-lockfile
    bun run test:scripts
    bun test scripts/cn-ui.test.ts
    cargo test --locked --manifest-path crates/herdr-cn-runtime/Cargo.toml
    cargo test --locked --manifest-path crates/herdr-cn-update/Cargo.toml
    cargo test --locked -p herdr-app -p herdr-shell
    python3 packaging/test_release.py

check: test

# Reads the pinned App tree from this checkout or another local Git repository.
cn-audit objects=".":
    python3 packaging/cn_patches.py --objects "{{objects}}"

notices:
    bun scripts/notices.ts

api-update:
    cargo test --locked -p herdr-app --test api_lock update_api_baseline -- --ignored --nocapture

api-bless:
    cargo test --locked -p herdr-app --test api_lock bless_api_baseline -- --ignored --nocapture

pre-release: test
    git diff --exit-code HEAD -- api/
    git diff --no-index --exit-code api/gpui-kit.d.ts api/released/gpui-kit.d.ts
    git diff --no-index --exit-code api/herdr.d.ts api/released/herdr.d.ts
