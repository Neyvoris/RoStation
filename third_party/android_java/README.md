# The Java side of Android

The client is a native library that calls Java through JNI. There is no Java machine here: these files answer the calls.

- `libjnivm/`: https://github.com/ChristopherHX/libjnivm at f24b98c, MIT, with Cordial's patches 0009 to 0012.
- `cordial/`: `native/` of https://github.com/luohoa97/cordial at 00c8420, GPL-3.0 (`cordial/LICENSE`). Only the files the client needs.

Changes made for RoStation:

- the device says what it is: PlayStation 4, RoStation, AMD Jaguar;
- an uncaught exception goes to the log (`jni_shim.cpp`), no `execinfo.h`;
- `NetworkUtils` gives no addresses: the PS4 has no `getifaddrs`.

`native/java_glue.cpp` gives them the log and a storage in memory, and says that there is no sound yet.
The names `cordial_*` are kept, so that the files can be compared with the originals.
