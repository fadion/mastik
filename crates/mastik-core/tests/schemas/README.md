# Figma's REST API spec

`figma-rest-api.json` is `openapi/openapi.yaml` of `github.com/figma/rest-api-spec`
(OpenAPI 3.1, `info.version` 0.47.0), converted from YAML to JSON and otherwise unchanged.
`tests/all/figma_in.rs` holds every file its tests hand the Figma reader to the response
schema of `GET /v1/files/:key`, so the hand-written inputs name only keys and values the API
can send.

To refresh it, convert the newest `openapi.yaml` with any YAML-to-JSON tool, for example:

    npx js-yaml openapi.yaml > figma-rest-api.json

then run `cargo test -p mastik-core --test all figma_in::`: a fixture the new spec refuses is a
key Figma renamed or dropped, which the reader may need to follow.

## Licence

MIT License

Copyright (c) 2023 Figma

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
