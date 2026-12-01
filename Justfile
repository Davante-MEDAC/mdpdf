set dotenv-load
set positional-arguments

# List Tasks
default:
    just --list

# Runs the Development-Kit Container
dkc:
    docker pull ghcr.io/leoborai/dkc:latest
    docker run -it --rm \
        -v $(pwd):/app \
        -w /app \
        ghcr.io/leoborai/dkc:latest

# Perform formatting and linting
fmt:
    cargo clippy --fix --workspace --allow-dirty --allow-staged --all-targets && cargo fmt

# Genera los PDF de md/ en out/ (vía Docker)
gen:
    mkdir -p out
    docker build -t mdpdf .
    docker run --rm \
        -v $(pwd)/md:/app/md:ro \
        -v $(pwd)/assets:/app/assets:ro \
        -v $(pwd)/out:/app/out \
        mdpdf
