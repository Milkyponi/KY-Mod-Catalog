# KY-Mod Catalog — Request Game Relay Worker

Cloudflare Worker (`kymod-request-relay`) powering `POST https://api.milkybrain.my.id/v1/mod-request`.
Validates and sanitizes game requests, enforces hashed-IP rate limiting via KV, and creates or upvotes (`+1 Vote`) GitHub Issues in `Milkyponi/ky-mod-catalog-data`.

## Endpoints

- `GET /v1/mod-request/health` (or `GET /health`) — Health check (`200 { ok: true, service: "kymod-request-relay" }`)
- `OPTIONS /v1/mod-request` — CORS preflight (`204`)
- `POST /v1/mod-request` — Submit a game request (`201` created, `200` upvoted, `400`/`413` invalid, `429` rate-limited, `503` unconfigured)

## Local Testing

Requires Node.js >= 22.6 (zero npm install needed):

```bash
cd worker
node --test
```

## Deployment Guide (Cloudflare)

1. **Authenticate Wrangler**
   ```bash
   cd worker
   npx wrangler login
   ```

2. **Create the KV Namespace for Rate Limiting**
   ```bash
   npx wrangler kv namespace create RATE_LIMIT_KV
   ```
   Copy the returned `id` into `worker/wrangler.toml` under `[[kv_namespaces]]` (replacing `REPLACE_WITH_YOUR_RATE_LIMIT_KV_ID`).

3. **Create a GitHub Fine-Grained PAT**
   - GitHub → Settings → Developer settings → Fine-grained tokens → Generate new token.
   - **Repository access:** Only select repositories → `Milkyponi/ky-mod-catalog-data`.
   - **Permissions:** Repository permissions → **Issues: Read and write** (nothing else).

4. **Store the Token as a Wrangler Secret** (never commit it to `wrangler.toml`)
   ```bash
   npx wrangler secret put GITHUB_TOKEN
   ```

5. **Configure Custom Route**
   Uncomment the `routes` block in `worker/wrangler.toml`:
   ```toml
   routes = [
     { pattern = "api.milkybrain.my.id/v1/mod-request*", zone_name = "milkybrain.my.id" }
   ]
   ```
   Ensure `api.milkybrain.my.id` has a proxied DNS record (orange cloud) in Cloudflare DNS (e.g. `AAAA` `100::` proxied).

6. **Deploy**
   ```bash
   npx wrangler deploy
   ```

7. **Verify Live**
   ```bash
   curl -i https://api.milkybrain.my.id/v1/mod-request/health
   ```
