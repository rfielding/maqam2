# maqam2: one specification, several implementations generated from it.
# LEANFM is the LeanFM checkout this project is checked with; override it on the command line.
LEANFM ?= $(HOME)/code/leanFM

.PHONY: help mcp spec-check serve claude book check clean

help:
	@echo "make mcp         write .mcp.json so Claude Code (or any MCP client) started here uses LeanFM"
	@echo "make spec-check  elaborate spec/Requirements.lean against LeanFM"
	@echo "make serve       run LeanFM's server with this project (http://127.0.0.1:8080)"
	@echo "make claude      start Claude Code here"
	@echo "make book        build book/main.pdf"
	@echo "make check       spec-check, then every implementation's own check"
	@echo "LEANFM=$(LEANFM)"

# .mcp.json holds this machine's absolute paths, so it is written here rather than kept in git.
mcp: $(LEANFM)/.lake/build/bin/leanfm-mcp
	@printf '{\n  "mcpServers": {\n    "leanfm": {\n      "command": "%s",\n      "args": ["--stdio", "--root", "%s", "--project", "."]\n    }\n  }\n}\n' \
	  "$(LEANFM)/.lake/build/bin/leanfm-mcp" "$(LEANFM)" > .mcp.json
	@echo "wrote .mcp.json (LeanFM at $(LEANFM))"

$(LEANFM)/.lake/build/bin/leanfm-mcp:
	$(MAKE) -C $(LEANFM) build

spec-check:
	cd $(LEANFM) && lake env lean $(CURDIR)/spec/Requirements.lean
	@echo "ok: spec/Requirements.lean elaborates"

serve:
	$(MAKE) -C $(LEANFM) serve PROJECTS="$(CURDIR)"

claude: mcp
	claude

book:
	$(MAKE) -C book

# Each implementation is impl/<name>/ with its own Makefile and a check target.
IMPLS := $(patsubst impl/%/Makefile,%,$(wildcard impl/*/Makefile))

check: spec-check
	@for i in $(IMPLS); do echo "== impl/$$i"; $(MAKE) -C impl/$$i check || exit 1; done

clean:
	-$(MAKE) -C book clean
	@for i in $(IMPLS); do $(MAKE) -C impl/$$i clean; done
