#!/usr/bin/env bash
# Disjoint checks selected by check_scope.py for hosted, public-source jobs.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$RUNNER_ENVIRONMENT" == github-hosted && "$RUNNER_OS" == Linux ]]
mkdir -m 700 "$XDG_RUNTIME_DIR"
read -ra selection <<< "$PACKAGES"
case "$TASK" in
  metadata)
    rustup show active-toolchain
    rustc -Vv
    cargo -V
    cargo metadata --locked --no-deps --format-version=1 >/dev/null
    cargo fmt --all
    ;;
  clippy)
    cargo fmt --all
    cargo clippy --locked --all-targets "${selection[@]}"
    ;;
  test)
    [[ -n "$PACKAGES" ]]
    cargo test --locked --no-fail-fast "${selection[@]}"
    ;;
  trial)
    cargo test --locked -p mousedraw-studio --features device-trial --lib trial:: | tee trial.log
    grep -Eq 'test result: ok\. [1-9][0-9]* passed' trial.log
    ;;
  psd-interop)
    python3 -m venv "$RUNNER_TEMP/psd"
    "$RUNNER_TEMP/psd/bin/pip" install --only-binary=:all: psd-tools==1.17.4 &
    install=$!
    cargo run --locked -p mousedraw-psd --example reference
    wait "$install"
    "$RUNNER_TEMP/psd/bin/python" tools/check-psd.py
    ;;
  frames|handover|diagnostics|brush-gpu|layers-gpu|refinement-gpu)
    bash tools/runner-packages.sh frames &
    install=$!
    case "$TASK" in
      diagnostics)
        cargo test --locked -p mousedraw-studio -p mousedraw-preview -p mousedraw-coop --features diagnostics --lib diagnostics
        ;;
      frames|handover) cargo test --locked -p mousedraw-studio --lib --no-run ;;
      brush-gpu) cargo test --locked -p mousedraw-preview --test impressions --no-run ;;
      layers-gpu) cargo test --locked -p mousedraw-composite-gpu --no-run ;;
      refinement-gpu) cargo test --locked -p mousedraw-fusion --test vulkan --no-run ;;
    esac
    wait "$install"
    case "$TASK" in
      frames)
        cargo test --locked -p mousedraw-studio --lib offscreen_draw_and_readback -- --ignored --nocapture
        ;;
      handover)
        cargo test --locked -p mousedraw-studio --lib offscreen_ -- --ignored --skip offscreen_draw_and_readback --nocapture
        ;;
      diagnostics)
        cargo test --locked -p mousedraw-studio --features diagnostics --lib offscreen_feedback_is_acknowledged -- --ignored --nocapture
        ;;
      brush-gpu)
        cargo test --locked -p mousedraw-preview --test impressions -- --ignored --nocapture
        ;;
      layers-gpu)
        cargo test --locked -p mousedraw-composite-gpu -- --ignored --nocapture
        ;;
      refinement-gpu)
        cargo test --locked -p mousedraw-fusion --test vulkan -- --ignored --nocapture
        cargo test --locked -p mousedraw-detail synthetic_gpu_dense_skip_and_resize_match_the_analytic_solution -- --ignored --nocapture
        ;;
    esac | tee gpu.log
    grep -Eq 'test result: ok\. [1-9][0-9]* passed' gpu.log
    ;;
  *) echo 'Unrecognized check' >&2; exit 2 ;;
esac
