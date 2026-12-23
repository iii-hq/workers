# Builds worker binaries side by side. Not for hand use:
# .github/scripts/harness_stack_build.sh runs it with
#   BUILD     binaries to build
#   NEEDS     <binary>:<pnpm project> pairs, a frontend its build embeds
#   BIN_DIR   where the binaries go
#   TARGET    root of the target directories
#   SHARED    1: one target directory for all (Cargo then builds one worker at
#             a time, reusing each other's dependencies); empty: one each
#
# One `make -j` serves every cargo: the `+` hands them make's jobserver, so
# the machine never runs more compilers than it has cores.
RUNNER_BINS := harness harness-integration
RUNNER      := $(filter $(RUNNER_BINS),$(BUILD))
WORKERS     := $(filter-out $(RUNNER_BINS),$(BUILD))
target_dir   = $(TARGET)$(if $(SHARED),,/$(1))
binary_of    = $(firstword $(subst :, ,$(1)))
ui_of        = $(lastword $(subst :, ,$(1)))
UIS         := $(sort $(foreach need,$(NEEDS),$(call ui_of,$(need))))

.PHONY: all $(addprefix build-,$(WORKERS)) build-runner $(addprefix ui-,$(UIS))
all: $(addprefix build-,$(WORKERS)) $(if $(RUNNER),build-runner)

$(addprefix ui-,$(UIS)):
	pnpm --dir $(@:ui-%=%) build

# A binary waits for the frontends it embeds, and for no other.
$(foreach need,$(NEEDS),$(eval $(if $(filter $(RUNNER_BINS),$(call binary_of,$(need))),build-runner,build-$(call binary_of,$(need))): ui-$(call ui_of,$(need))))

$(addprefix build-,$(WORKERS)): build-%:
	+cargo build --locked --release --timings --target-dir $(call target_dir,$*) --manifest-path $*/Cargo.toml --bin $*
	install -m 0755 $(call target_dir,$*)/release/$* $(BIN_DIR)/$*

# The harness and its integration runner share a workspace: one build compiles
# the harness crate once for both.
build-runner:
	+cargo build --locked --release --timings --target-dir $(call target_dir,harness) --manifest-path harness/Cargo.toml $(addprefix -p ,$(RUNNER))
	install -m 0755 $(addprefix $(call target_dir,harness)/release/,$(RUNNER)) $(BIN_DIR)
