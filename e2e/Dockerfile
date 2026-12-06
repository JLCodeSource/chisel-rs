# One image for every container of the topology (docs/e2e-containers.md): the two chisel
# binaries and the probe, which is the targets and the checks. The base must have a glibc at least
# as new as the one the Rust binary was built against: ubuntu:24.04 is CI's runner; set
# E2E_BASE_IMAGE for a newer host.
ARG BASE_IMAGE=ubuntu:24.04
FROM ${BASE_IMAGE}
COPY bin/chisel-rs bin/chisel-go bin/probe /usr/local/bin/
CMD ["sleep", "infinity"]
