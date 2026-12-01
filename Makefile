VERSION=$(shell git describe --abbrev=0 --tags)
BUILD=$(shell git rev-parse HEAD)
DIRBASE=./build
DIR=${DIRBASE}/${VERSION}/${BUILD}/bin

LDFLAGS=-ldflags "-s -w ${XBUILD} -buildid=${BUILD} -X github.com/jpillora/chisel/share.BuildVersion=${VERSION}"

GOFILES=`go list ./...`
GOFILESNOTEST=`go list ./... | grep -v test`

all:
	@goreleaser build --skip-validate --single-target --config .github/goreleaser.yml

freebsd: lint ${DIR}
	env CGO_ENABLED=0 GOOS=freebsd GOARCH=amd64 go build -trimpath ${LDFLAGS} ${GCFLAGS} ${ASMFLAGS} -o ${DIR}/chisel-freebsd_amd64 .

linux: lint ${DIR}
	env CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -trimpath ${LDFLAGS} ${GCFLAGS} ${ASMFLAGS} -o ${DIR}/chisel-linux_amd64 .

windows: lint ${DIR}
	env CGO_ENABLED=0 GOOS=windows GOARCH=amd64 go build -trimpath ${LDFLAGS} ${GCFLAGS} ${ASMFLAGS} -o ${DIR}/chisel-windows_amd64 .

darwin: ${DIR}
	env CGO_ENABLED=0 GOOS=darwin GOARCH=amd64 go build -trimpath ${LDFLAGS} ${GCFLAGS} ${ASMFLAGS} -o ${DIR}/chisel-darwin_amd64 .

docker:
	@docker build .

dep: ## Get the dependencies
	@go install github.com/goreleaser/goreleaser/v2@latest
	@go install github.com/boumenot/gocover-cobertura@latest
	@go mod tidy

lint: ## Lint the files
	@go fmt ${GOFILES}
	@go vet ${GOFILESNOTEST}

${DIR}:
	mkdir -p ${DIR}

test: ${DIR} ## Run unit tests
	@go test -coverprofile=${DIR}/coverage.out -race -short ${GOFILESNOTEST}
	@go tool cover -html=${DIR}/coverage.out -o ${DIR}/coverage.html
	@gocover-cobertura < ${DIR}/coverage.out > ${DIR}/coverage.xml

release: lint test
	goreleaser release --config .github/goreleaser.yml

clean:
	rm -rf ${DIRBASE}/*

.PHONY: all freebsd linux windows docker dep lint test release clean

.PHONY: conformance
conformance:
	cd conformance && go run ./cmd/matrix

# Matrix plus the ratchet gate (what CI runs).
.PHONY: ratchet
ratchet: conformance
	cd conformance && go run ./cmd/ratchet

# Go-chisel coverage gap report: conformance/coverage/report.md (see conformance/coverage/README.md).
.PHONY: coverage
coverage:
	cd conformance && go run ./cmd/coverage

# Opt-in slow lane (default keepalive and other long timers): docs/slow-lane.md.
.PHONY: ratchet-slow
ratchet-slow:
	SLOW=1 $(MAKE) ratchet
