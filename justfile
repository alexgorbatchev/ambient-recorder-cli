set dotenv-load := false

# Apply the deployment target to every CGO object, including runtime/cgo.
export MACOSX_DEPLOYMENT_TARGET := "14.2"
export CGO_CFLAGS := env("CGO_CFLAGS", "-O2 -g") + " -mmacosx-version-min=14.2"
export CGO_LDFLAGS := env("CGO_LDFLAGS", "-O2 -g") + " -mmacosx-version-min=14.2"
export TMPDIR := justfile_directory() + "/.tmp"

version := env("RECORDER_VERSION", "dev")
link_flags := "-X main.version=" + version + " -extldflags=-Wl,-sectcreate,__TEXT,__info_plist," + justfile_directory() + "/internal/capture/Info.plist"

default:
    @just --list

native:
    mkdir -p .tmp
    sh scripts/build-native.sh

build: native
    mkdir -p bin
    go build -work -trimpath -ldflags={{ quote(link_flags) }} -o bin/ambient-recorder ./cmd/ambient-recorder

run *args: build
    bin/ambient-recorder {{ args }}

run-ai *args: build
    AGENT=1 bin/ambient-recorder {{ args }}

# Build, sign, and register a protected ambient-recorder development override.
dev-bootstrap $dotfiles_dir=(env("HOME") / ".dotfiles"):
    base="$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null || echo v0.0.0)" && revision="$(git rev-parse --short HEAD)" && just --set version "999.0.0-dev--${base#v}+$revision" build
    codesign --force --sign - bin/ambient-recorder
    codesign --verify --strict bin/ambient-recorder
    bun run scripts/devBootstrap.ts

test: native
    mkdir -p .tmp
    go test -work -race ./...

vet: native
    go vet -work ./...

lint: vet
    go mod tidy -diff
    test -z "$(gofmt -l cmd internal)"

test-bootstrap:
    bun test ./scripts/devBootstrap.test.ts

check: lint test build

# Build, verify, and package the native architecture. Set RECORDER_VERSION=X.Y.Z.
release: check
    codesign --force --sign - bin/ambient-recorder
    sh scripts/package-release.sh

# Prepare dependencies and generated assets for local development
setup:
    test "$(uname -s)" = Darwin || { echo "ambient-recorder development requires macOS and Xcode command-line tools" >&2; exit 1; }
    mkdir -p .tmp
    go mod download
    just native
