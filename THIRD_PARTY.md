# Third-party code

Code adapted from other projects and kept in this repository, with its licence. (Libraries the
engine links, such as GDAL, PROJ and GEOS, are dependencies with their own licences, not copies.)

## WhiteboxTools, next generation

`engine/src/hydro.rs` adapts algorithms of
[whitebox_next_gen](https://github.com/jblindsay/whitebox_next_gen) (crate `wbtools_oss`,
commit `cd246756b68d7ab14a8ee1685a083c1cceaf98f2`): least-cost breaching and D8 flow
accumulation (`flow_accum_full_workflow`), Wang and Liu's depression filling, the wetness,
sediment transport and stream power indices, the curvatures (`curvature_tools`) and geomorphons.
It is offered under MIT OR Apache-2.0; agrotwin takes it under the MIT licence:

```text
MIT License

Copyright (c) 2021-2026 John Lindsay, Whitebox Geospatial Inc.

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
```
