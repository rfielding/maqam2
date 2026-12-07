# maqam2 Mojo implementation: the engine, the --render and --bench hooks, and the live audio path
# (ALSA on Linux, CoreAudio on macOS).
MOJO    ?= mojo
FLAGS   ?= -O3 -I src
BIN     := build/maqam-live
SRC     := $(wildcard src/*.mojo)
TESTS   := $(wildcard tests/test_*.mojo)
UNAME   := $(shell uname -s)
ifeq ($(UNAME),Darwin)
LINK    ?= -Xlinker -framework -Xlinker AudioToolbox -Xlinker -framework -Xlinker CoreAudio \
           -Xlinker -framework -Xlinker CoreFoundation
PRELOAD :=
else
LINK    ?= -Xlinker -lasound
# the failing-allocator seam of signal-chain.md 9 (tests/allocwatch.mojo), Linux only
PRELOAD := build/allocwatch.so
endif

SESSION ?= ../../patches/default.mq
CYCLES  ?= 4
RATE    ?= 48000
WAV     ?= render.wav
ONSETS  ?= render.onsets.jsonl
SECONDS ?= 10
NAM     ?=

.PHONY: build check check-macos render bench bench-nam run clean

build: $(BIN)

$(BIN): $(SRC)
	@mkdir -p build
	$(MOJO) build $(FLAGS) $(LINK) src/main.mojo -o $(BIN)

build/allocwatch.so: tests/allocwatch.mojo
	@mkdir -p build
	$(MOJO) build --emit shared-lib tests/allocwatch.mojo -o $@

# Every test is a program that exits nonzero naming its first failed expectation.
# test_audio_alloc runs with the allocation watcher preloaded (Linux), which it then requires.
check: build $(PRELOAD)
	@mkdir -p build/tests
	@set -e; for t in $(TESTS); do \
	  n=$$(basename $$t .mojo); \
	  echo "== $$n"; \
	  $(MOJO) build $(FLAGS) $(LINK) -I tests $$t -o build/tests/$$n; \
	  if [ "$$n" = test_audio_alloc ] && [ -n "$(PRELOAD)" ]; then \
	    LD_PRELOAD=$(abspath $(PRELOAD)) MAQAM_ALLOCWATCH=1 ./build/tests/$$n; \
	  else \
	    ./build/tests/$$n; \
	  fi; \
	done
	@echo "all tests passed"

# Compiles the program for Apple Silicon macOS (an object file, not linked): checks that the
# CoreAudio path builds from any host. Running it needs a Mac.
check-macos:
	@mkdir -p build
	$(MOJO) build $(FLAGS) --target-triple arm64-apple-macosx14.0 --target-cpu apple-m1 --emit object src/main.mojo -o build/maqam-live-macos.o
	@echo "macOS arm64 object built: build/maqam-live-macos.o"

render: build
	./$(BIN) --render $(SESSION) --cycles $(CYCLES) --rate $(RATE) --wav $(WAV) --onsets $(ONSETS)

bench: build
	./$(BIN) --bench $(SESSION) --seconds $(SECONDS) --frames 64 --rate 48000 $(if $(NAM),--nam $(NAM))

bench-nam:
	@mkdir -p build
	$(MOJO) build $(FLAGS) tests/bench_nam.mojo -o build/bench_nam
	./build/bench_nam

# The live TUI on the default audio devices (terminal.md 2); `load <file>` loads a session.
run: build
	./$(BIN)

clean:
	rm -f build/maqam-live build/bench_nam render.wav render.onsets.jsonl
	rm -f build/allocwatch.so build/maqam-live-macos.o
	rm -f build/tests/*
