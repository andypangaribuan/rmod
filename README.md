<!-- 
# set your personal information
git config user.name "Andy Pangaribuan"
git config user.email "iam.pangaribuan@gmail.com"
-->

# rmod

Lightweight, modular Rust toolkit designed for composable and maintainable architecture.

## Prerequisites

- [Devbox](https://www.jetify.com/devbox)

## Toolchain

- **Rust:** 1.100
- **Cargo:** Managed via `rustup`
- **Edition:** 2024

Rust is managed using `rustup` inside Devbox to ensure exact version parity with official Rust releases.

---

## Getting Started

1. Enter the Devbox environment:

    ```bash
    ./.taskfile shell
    ```

2. Build the project:

   ```bash
   cargo build
   ```

## Notes

- Do not install Rust globally; always use devbox shell.
- Rust versions are pinned via rustup, not nixpkgs, to avoid version lag.
- RUSTUP_HOME location is on `~/.devbox/global/rust-1.100/.rustup`
- CARGO_HOME location is on `~/.devbox/global/rust-1.100/.cargo`
- LIBRARY_PATH location is on `~/.devbox/global/rust-1.100/.devbox/nix/profile/default/lib`

---

## Documentation

- [Architecture](docs/architecture.md)
- [Design Decisions](docs/design-decisions.md)
- [Security](docs/security.md)
- [Testing & Release](docs/testing-and-release.md)
- [Agent Guidelines](AGENTS.md)
