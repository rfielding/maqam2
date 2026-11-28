# maqam2: one specification, several implementations generated from it.
# LEANFM is the LeanFM checkout this project is checked with; override it on the command line.
LEANFM ?= $(HOME)/code/leanFM

.PHONY: help mcp spec-check mapping-check serve claude book check clean

help:
	@echo "make mcp         write .mcp.json so Claude Code (or any MCP client) started here uses LeanFM"
	@echo "make spec-check  elaborate spec/Requirements.lean against LeanFM"
	@echo "make serve       run LeanFM's server with this project (http://127.0.0.1:8080)"
	@echo "make claude      start Claude Code here"
	@echo "make book        build book/main.pdf"
	@echo "make mapping-check IMPL=<name>  validate impl/<name>/Implementation.lean against the registry"
	@echo "make check       spec-check, then every implementation's mapping-check and own check"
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

# Validate one implementation's mapping with LeanFM's validateImplementationSpec: the registry and
# the mapping are elaborated together as logs/mapping-check/<name>/Check.lean (logs/ is not in
# git), with the files the registry includes linked beside it, so every actor and message must be
# bound and every justification must name a requirement reference.
MAPDIR = $(CURDIR)/logs/mapping-check/$(IMPL)
mapping-check:
	@test -n "$(IMPL)" || { echo "usage: make mapping-check IMPL=<name>"; exit 2; }
	@test -f impl/$(IMPL)/Implementation.lean || { echo "impl/$(IMPL)/Implementation.lean is missing"; exit 1; }
	@mkdir -p $(MAPDIR)
	@ln -sfn $(CURDIR)/spec/Requirements.proto $(MAPDIR)/Requirements.proto
	@ln -sfn $(CURDIR)/spec/behavior $(MAPDIR)/behavior
	@{ cat spec/Requirements.lean; grep -v '^import ' impl/$(IMPL)/Implementation.lean; \
	  printf '%s\n' '' '#eval show IO Unit from do' \
	    '  match LeanFM.validateImplementationSpec Project.Requirements.requirements Project.Implementation.implementation with' \
	    '  | [] => IO.println "ok: impl/$(IMPL)/Implementation.lean validates"' \
	    '  | es => throw (IO.userError (String.intercalate "\n" es))'; } > $(MAPDIR)/Check.lean
	cd $(LEANFM) && lake env lean $(MAPDIR)/Check.lean

check: spec-check
	@for i in $(IMPLS); do echo "== impl/$$i"; \
	  if [ -f impl/$$i/Implementation.lean ]; then $(MAKE) --no-print-directory mapping-check IMPL=$$i || exit 1; fi; \
	  $(MAKE) -C impl/$$i check || exit 1; done

clean:
	-$(MAKE) -C book clean
	@for i in $(IMPLS); do $(MAKE) -C impl/$$i clean; done
