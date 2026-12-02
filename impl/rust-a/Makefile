# impl/rust-a. Targets per spec/Requirements.lean, markdown section implementations.
CARGO ?= cargo
BIN := target/release/maqam-live
RATE ?= 48000
WAV ?= render.wav
ONSETS ?= render.onsets.jsonl
SECONDS ?= 10

.PHONY: build check render bench run clean

build:
	$(CARGO) build --release --workspace

check: build
	$(CARGO) test --release --workspace

render: build
	@test -n "$(SESSION)" && test -n "$(CYCLES)" || { echo "usage: make render SESSION=<path.mq> CYCLES=<n> [RATE=$(RATE)] [WAV=$(WAV)] [ONSETS=$(ONSETS)]"; exit 2; }
	$(BIN) --render $(SESSION) --cycles $(CYCLES) --rate $(RATE) --wav $(WAV) --onsets $(ONSETS)

bench: build
	@test -n "$(SESSION)" || { echo "usage: make bench SESSION=<path.mq> [NAM=<path.nam>] [SECONDS=$(SECONDS)]"; exit 2; }
	$(BIN) --bench $(SESSION) --seconds $(SECONDS) --frames 64 --rate 48000 $(if $(NAM),--nam $(NAM))

run: build
	$(BIN)

clean:
	$(CARGO) clean
