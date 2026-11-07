I checked the change against the brief and ran the parser tests.

```json
{"id":"G1-S1","sha":"0000000000000000000000000000000000000000","verdict":"rework","findings":[]}
```

The review:

```json
{"contract":"caster.review/1","id":"G1-S2","sha":"9c1e2d4f00112233445566778899aabbccddeef",
 "reviewer":"sonnet",
 "lenses":[{"name":"correctness","score":8},{"name":"tests","score":7},{"name":"architecture","score":9}],
 "verdict":"Merge with fixes",
 "confirmed":"The loader rejects unknown keys; the entry test goes through main.",
 "findings":[
  {"n":1,"severity":"MUST","lens":"correctness","file":"src/config.rs","line":42,
   "summary":"An empty file is read as an error","evidence":"load returns Err on a zero-length read",
   "failure_scenario":"A fresh project with an empty app.toml fails to start","fix":"Treat empty as defaults",
   "decision":null},
  {"n":2,"severity":"should","lens":"tests","file":"tests/cli.rs","line":"7",
   "summary":"The entry test does not check the message","evidence":"only the exit code is asserted",
   "failure_scenario":"A wrong key name in the message goes unnoticed","fix":"Assert the key in stderr",
   "decision":"later"}
 ],
 "also":["The config module could use a doc comment."]}
```
