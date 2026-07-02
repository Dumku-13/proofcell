# The Range — lab targets

Reproducible, intentionally-vulnerable targets for rangeforge to attack. Everything
here is **lab-only** and isolated from the internet.

## Docker network (`docker/docker-compose.yml`)

A small "corporate" network on an **isolated** bridge (`10.13.37.0/24`, `internal: true`
— the containers have no route to the internet). Reached from the host via loopback
port-forwards, all of which are in `scope.yaml`.

| Service      | Lab IP        | Host access            | What it is                     |
|--------------|---------------|------------------------|--------------------------------|
| DVWA         | 10.13.37.10   | http://127.0.0.1:8081  | Damn Vulnerable Web App        |
| Juice Shop   | 10.13.37.11   | http://127.0.0.1:8082  | OWASP Juice Shop               |
| MySQL 5.7    | 10.13.37.20   | 127.0.0.1:3307         | DB with weak creds (root/root) |

### Commands (once Docker Desktop's engine is running)

```bash
# from the rangeforge/ directory
docker compose -f range/docker/docker-compose.yml up -d      # bring up
docker compose -f range/docker/docker-compose.yml ps         # status
docker compose -f range/docker/docker-compose.yml down -v    # tear down + wipe

# reset to a clean state
docker compose -f range/docker/docker-compose.yml down -v && \
docker compose -f range/docker/docker-compose.yml up -d
```

First `up` pulls the images (a few hundred MB) — that traffic goes over the host's
Docker engine, not the isolated `labnet`, so it works despite `internal: true`.

## VMs (`vms/`)

Metasploitable and your Windows VM attach over a host-only network (`192.168.56.0/24`,
also in `scope.yaml`). Docs to be added in a later phase.
