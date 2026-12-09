# App backends and the network

Synced with docs/agents on 2026-11-24

A page can reach files from its own package, its own app backend, and the network. ACDE routes backend HTTP inside the same runtime process. Other programs on the machine cannot connect to that route.

## The app backend

The built manifest points to the backend's JavaScript module under `/app/<id>/backend/`. The backend exports an object with a `fetch(request)` method that returns a standard `Response`. It runs in its own JavaScript isolate.

Backends can store files in their own persistent data directory and run a native worker packaged with the application. The backend API provides binary input, output, and a separate stderr stream. ACDE stops the worker when its backend stops.

By default each window has its own backend. An app can share a backend among its windows or keep it running after the last window closes. `location.reload()` starts a window's own backend again; a same-origin navigation (a link, assigning `location.href`, going back to another document) only loads the new page and the backend keeps running. HTTP streaming and EventSource are supported. WebSocket connections to the application backend are unavailable.

## Where a request goes

| Request | Goes to |
| --- | --- |
| Same origin (`http://acde.local/...`), `GET` / `HEAD`, a file that exists in the package or in a folder lent to the app | The file, read directly. Symbolic links that lead outside the folder are treated as missing. |
| Same origin, anything else; or `localhost:<port>` (also `127.0.0.1`, `[::1]`, `0.0.0.0`) when the app has a backend | The app's own backend. If it is not up yet, the request retries for 10 seconds. |
| Same origin without a backend | Fails, with a message that the app has neither this file nor a backend. |
| Any other host (`http`, `https`, `ws`, `wss`) | The network: system DNS, TCP, TLS with certificate and host name checks (HTTP/1.1 only). Responses are not decompressed automatically. |

### Proxies for pages

If `http_proxy`, `https_proxy` or `all_proxy` is set (either case, lowercase first), only the variables are used, on every platform. Otherwise the runtime asks the platform: Windows Internet settings (including WPAD and configuration scripts), macOS system configuration (including PAC scripts, up to 10 seconds), and nothing on Linux. `no_proxy` (names with subdomains, IPs, CIDR, ports, `*`) applies to system settings too. Localhost, loopback addresses and the app's backend are always direct. HTTP proxies are used through `CONNECT` tunnels, SOCKS4a and SOCKS5 are supported, and when a PAC answer lists several proxies they are tried in order with every failure reported. Proxy authentication, `https://` proxies and Linux desktop-environment proxy settings are not supported.

## Browser rules

The page's origin is `http://acde.local`, and requests follow the same rules as in a browser:

- Cross-origin requests carry `Origin`, `Referer`, `User-Agent` and `Accept-Language`. CORS is enforced: anything beyond a simple request sends a preflight `OPTIONS` first (not cached), and a response that does not allow this origin is a network error (`TypeError` whose `cause` starts with `CORS:`). Only safelisted and exposed response headers are visible.
- `mode: 'no-cors'` allows only simple methods and headers and returns an opaque response; `mode: 'same-origin'` refuses other origins. Redirects are followed with CORS checked at each step.
- Cross-origin requests neither send nor store cookies (see [storage](storage.md)). Cookies with the app's own backend work as usual.
- Forbidden headers (`Host`, `Cookie`, `Origin`, `Referer`, `Accept-Encoding`, `Sec-*`, `Proxy-*` …) are dropped if a page sets them. Synchronous XHR only reaches package files.
- Bodies are read as the Fetch standard says (a read body is locked; a null body is never "used"). A `Request` whose URL contains a user name or password throws.
- Classic `<script src>` from another host runs without CORS, as in a browser.
- Large files picked or dropped by the user can be sent as request bodies, multipart form parts and WebSocket messages without the page reading them first (see [files](../apps/files.md)).

## Seeing requests

During development every request is recorded with its method, URL, status, sizes, time and error, and `acdev network` lists them. A request that cannot be served says why: no such file and no backend, or not an address of this app. Tools can also answer requests with fake responses (the `route` tool of acdev's MCP server and test driver), see [the dev channel](../dev/dev-channel.md).

## For developers

[web/backend.md](../../../agents/web/backend.md) (backend modules, native workers, routing, proxies, CORS), [runtime/layout.md](../../../agents/runtime/layout.md) ("应用后端").
