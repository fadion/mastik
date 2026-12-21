# Sketch's file format schema

`sketch-file-format.schema.json` is `dist/file-format.schema.json` of the npm package
`@sketch-hq/sketch-file-format` 6.5.0, unchanged: a JSON Schema (draft-07) for a whole Sketch
file, its entries parsed and merged into one object (`document`, `meta`, `user`, `pages`).
`tests/all/sketch_schema.rs` holds every Sketch file Mastik writes to it.

The package's repository (`sketch-hq/sketch-document`) was archived in April 2025, so 6.5.0 is
the last version. To refresh it should one follow:

    curl -L -o sketch-file-format.schema.json \
      https://unpkg.com/@sketch-hq/sketch-file-format@<version>/dist/file-format.schema.json

## Licence

MIT License

Copyright (c) 2019 Sketch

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
