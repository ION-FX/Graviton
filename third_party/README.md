# Third-party code with changes of ours

## rquickjs-sys

The JavaScript engine: [rquickjs-sys](https://github.com/DelSkayn/rquickjs) 0.15.0 from crates.io
(commit 65683b3), which contains [QuickJS-ng](https://github.com/quickjs-ng/quickjs) 0.18.0.
Both are under the MIT license, see `rquickjs-sys/LICENSE` and `rquickjs-sys/quickjs/LICENSE`.
`Cargo.toml` puts it in the place of the published crate with `[patch.crates-io]`.

Left out: tests, documentation, examples, command line tools, and support for WebAssembly,
Windows, macOS and 32-bit systems. `build.rs` is new; `tools/release.sh` uses it
to optimise the engine with counts of what runs.

Changes to the C code are marked with `graviton:`:

- Functions refer to one shared text of their script instead of holding a copy each. Bytecode
  contains that text once.
- Functions out of bytecode are made when they are first called; until then the part that only a
  call needs stays in the bytecode (`JSCode`, `js_load_function`). `JS_RestFunctions` puts those
  away again that have not been called for a while. `JS_READ_OBJ_STATIC` says that the bytecode
  stays where it is, so that it need not be copied.
- Texts and bytecode are in compressed parts (`JSBlob`) if the host has set `JS_SetSourcePacker`.
  `JS_PackSources` lets go of unpacked parts and compresses the texts of other scripts.
- Bytecode of modules keeps import attributes, and the imports are looked up once the module is
  complete, so that import cycles work. `JS_EVAL_FLAG_NO_RESOLVE` compiles without looking them up.
- Debugging output needs `JS_ENABLE_DUMPS`; it used to cost 16 bytes in every string.
- `Date.parse` takes a minus after a time for an offset from UTC instead of skipping it.
- `JS_SetImportFunction` lets the host answer `import()`.
- `JS_SetEvalFunction` lets the host say whether a text may become code (`eval`, `new Function`).
- `JS_ListProperties` makes what classes of the browser have enumerable, and their constants constant.
- `JS_READ_OBJ_INNER_NAMES` makes private symbols of the names in a script that begin with `_`, so that
  pages do not see what the browser keeps in its objects. `JS_DefineKept` gives a class an attribute that is
  kept like that.
- `JS_GuardProperties` makes calls of the browser's own functions a `TypeError` if there are too few
  arguments or `this` is nothing that they are for, unless the call comes from their own script.
  `JS_SetFunctionLength` says how many arguments they want, `JS_SetBrands` how nodes are known, also those
  that are in another window by now and whose calls go to a function of the browser instead, and
  `JS_SetFunctionCalls` which ones only the browser constructs or answer with a rejected promise. Accessors
  are called `get x` and `set x`, whatever they were made of.
  Each class gets functions of its own: one that an earlier class has as well is copied
  (`js_own_function`), as no two classes of a browser have the same function.
- `JS_SetPlaces` and `JS_GivePlaces` give plain objects something at the numbers 0, 1, 2 and so on
  without keeping it there, like the frames of a window or the words of a `DOMTokenList`. One object of
  a context can also be asked to add what is new before it says that it does not have a property, and is
  told its name: the names of elements, which are variables of the window. `Object.preventExtensions`
  fails for all of them, as what they have changes without being asked.
- `Error.stackTraceLimit` and `Error.prepareStackTrace` are properties like all others, and
  `JS_SetErrorsQuiet` is for scripts of another origin.
- Functions made in C keep their number whole. With 16 bits, a page that asked for more than 32 767 functions of a
  frame got others instead of them.
- `for (k in o)` ends when `o` cannot be made an object, for example for want of memory, instead of reading through nothing.
- `JS_NewPlainOrder` makes the function that sorts plain text by the places that the browser gives its characters.
- `JS_IsOwnProxy` tells proxies of the browser's own scripts from those of a page, which are no nodes.
- `JS_CalledOn` tells functions that can also be used with `new` what they have been called on, so that the methods
  of an object in another window know that object.
- `JS_PropertyKinds` tells whether an object has hidden properties, accessors and the like, for objects that
  windows share: to ask for each property took longer than to send them all.
- `JS_PlainPart` copies an ordinary list or record in one go for another window. Most of what windows share is of that kind.
- `JS_ReadsQuietly` tells whether a script runs when a property is read, for those who wait in another window.
- `Object.assign` and `{...x}` look at each property only when it is its turn whether it is enumerable, as
  a getter may change that for the rest.
- What is only made when it is first used, like most built-in functions, is made the next time if there was
  no memory for it. It was `undefined` from then on.
- `JS_NewListFrom` makes lists like `NodeList` that are as fast as arrays. Their own `length` is not listed
  among their properties.
- Values take 8 bytes on 64-bit systems too (NaN boxing), and so do properties: accessors and
  properties made on demand are in a block of their own. `src/bindings.rs` and
  `src/inlines/ptr_64.rs` follow.
- Every runtime has a heap of its own (`quickjs-heap.h`, new) instead of calling `malloc`. Blocks
  have no header, objects are found through the heap instead of a linked list, and
  `JS_TrimHeap` returns unused pages to the system. The rest of the browser shares another heap of
  this kind (`JS_HostTake` and so on, see `src/heap.rs`). With `-DFORCE_GC_AT_MALLOC` and the
  address sanitizer every block comes from `malloc`, so that wrong uses are noticed.
- `JS_GetHeapParts` tells what the memory is used for.
- Objects have only the fields that their class needs. Small ones hold their properties, functions
  their closure variables. `length`, `name` and `prototype` of a function are made when somebody
  asks for them. Weak references are in a table of the runtime.
- Objects whose properties or prototype are changed in the same way go on sharing their shape.
- `Map` and `Set` keep their records in one block instead of a block for each.
- Regular expressions can have 65534 groups instead of 254.
- The next garbage collection is due later if the last one found little garbage.
- The parser finds all pairs of brackets in one pass (`js_scan_brackets`) instead of reading ahead
  from each `(`, `[` and `{` to see whether an arrow function or a pattern begins. Names that were
  used before are found without looking them up in the table of atoms.
- Lookups along the prototype chain are remembered, also that there is no such property: 512 entries
  per runtime (`js_prop_cache_get`), found by the number of the object's shape (`JSShape.id`) and
  the atom. A shape loses its number when it is changed in place. Any change to the shape of an
  object that is a prototype makes all entries but those for own properties invalid
  (`js_proto_changed`); code that changes such an object in another way than `add_property`,
  `js_shape_prepare_update` or `js_change_shape` has to call it. What a new property or prototype
  does to a shape is remembered too (`js_next_shape`), until the next garbage collection.
- The interpreter calls functions that are not written in JavaScript without a frame of its own. With Clang on
  x86-64 it always begins at the same place in a line of the cache, as simple loops are slower at others.
- The garbage collector fetches objects into the cache before it looks at them, and
  `JS_FreeRuntime` does not look for garbage first: everything is.
- `RegExp.$1` to `$9`, `lastMatch` and the others that all browsers have (`js_regexp_remember`). Scripts of the
  browser itself, whose names begin with `graviton:`, do not change them.
- Handlers of a `Proxy` do not hear of private symbols (`JS_NewPrivateSymbol`), which go to the target
  (`get_proxy_method_for`). The host marks its objects with them, and scripts must not learn them.
- `for`-`of`, destructuring and spread go over arrays without an iterator while nobody has changed how
  that works. The place of `next` on the stack then holds the index (`js_is_array_iteration`).
- The methods of `RegExp.prototype` do not ask a regular expression for its flags and `exec` if
  nobody has changed them (`js_regexp_is_plain`), and make no arrays for matches that only they see.
- `Object.assign` and `{...o}` copy objects of plain values without a list of their names; an empty
  target gets the shape of the source (`js_copy_plain_object`).
- Regular expressions count their steps across calls, so that many short matches can be interrupted too.
- On Windows, local time follows the rules for the date itself instead of those of today.
- Running out of memory while an array of a subclass, or a bound function, is made, or while a script
  is compiled, does not crash.
- Strings of one ASCII character exist once per runtime.
- `sort` with a function gives the order that Chrome gives, also if the function never returns 1 or 0.
- Dates as text end in the name of the time zone (`js_zone_name`). On Windows it comes from the host, and so does the
  offset before 2010 (`JS_SetZoneFunctions`): Windows itself has names in the user's language and the rules of the last years.
- A local time that comes twice when the clocks are changed is the first one, and one that is left out counts from before.
- A negative number that is no integer of 32 bits is compared with a negative BigInt the right way round.
- A comparison or a copy of a value does the jump behind it at once, `===` knows without a call that `undefined`, `null`
  and booleans only equal themselves, and the functions behind the operators try numbers of any size first.
- Clang keeps what every opcode needs in registers (`KEEP_IN_REGISTERS`), whatever was counted.
- `build.rs` also counts with Clang which parts run often (`GRAVITON_JS_COUNT`), not only with GCC.
- `for await` does not close an iterator that has failed (`js_for_await_of_next`).
- An asynchronous generator that has ended answers all requests that wait, not only the next one.
- Outside of `[ ]` the flag `v` of a regular expression forbids nothing more than `u`.
- `f(...x)` and `apply` take 131072 arguments instead of 65535.
- Scripts can catch that a string or a buffer would be too large.
- `{...'ab'}` has the characters of the string.
- An array that cannot get another element keeps its length.
- The `stack` of an error begins with what the error says, as in Chrome, and can be set to anything. The first line
  is added when `stack` is read (`js_error_stack_text`).
- A function of another window that runs in this one is one line in the `stack`, not all that leads there
  (`js_frame_kind`).
- Functions of another context of the same runtime are not in the `stack`: the scripts of a page must not get at
  those of an extension that way (`js_frame_elsewhere`).
- A `FinalizationRegistry` does not keep an object alive that is registered as its own token.
- `Object.defineProperty` on a `Proxy` accepts what the target took if the description says `writable: true` or
  nothing about it, and on a proxy of the browser itself (`js_is_own_proxy`) whatever that took.
- A getter or setter that the `getOwnPropertyDescriptor` of a `Proxy` tells of is one for whoever asks; it was a
  property with the value `undefined`. What it says of a property of the target that can no longer change has to be true.
- `Math` has the functions beyond the roots from fdlibm (`quickjs/fdmath.h`), as Firefox and Chrome do, so that the last
  digits are the same on all systems. `build.rs` forbids the compiler to join a multiplication and an addition.
- What a page changes in the objects that were there before it (`JS_KeepFirst`) is only there for the page. The scripts of
  the browser find what was there first (`js_sees_first`), also by way of native functions and after an `await`. The first
  value is put aside when it is changed (`js_keep_first`), so that nothing is slower before that. `JS_GetForPage`,
  `JS_GetForAsker` and the like are for the handlers of proxies, which have to answer as the page sees it.
- The `stack` of an error shows no functions of the browser's own scripts, nor its native ones
  (`js_is_hidden_file`, `js_hides_native`, `JS_SetBrowserFunctions`). With the environment variable `GRAVITON_STACKS` it does.
  Functions without a name, `eval` and native functions read as in Chrome there.
- A call is where the last name before it is, or `new`, or the `(` if there is no such name, and not where its arguments end.
- A script can begin at any line and column of a file, and one that a script has made is called `<anonymous>` in a
  `stack` (`JS_SetScriptStart`).
- `JS_IsRunning` says whether any function runs, for the host to know when promises are to be told.

`tests/props.js` checks that none of these shortcuts can be noticed.

`builtin-*.h` hold bytecode, made with `cargo test make_engine_scripts -- --ignored`. They have to be made anew when the bytecode format, the opcodes or the list of
predefined atoms changes.
