# DeepFilterNet native inference and model provenance

Aurora's native inference code here is DeepFilterNet libDF v0.5.6, vendored from
the release archive documented in PATCHES.md, with the changes listed there.
Its native source license is MIT OR Apache-2.0; the upstream LICENSE-MIT and
LICENSE-APACHE files are preserved unchanged beside this document.

The embedded model DeepFilterNet3_onnx.tar.gz is 7,983,136 bytes, SHA-256
c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616.
As PATCHES.md records, it matches the unmodified DeepFilterNet release model.
The model's bytes also match the cached Fluxer upstream source at commit
69c9ba5264b08dc033bcb63573b11791d0824ec0, path
fluxer_app/src/features/voice/utils/noise_suppression/deepfilternet3/.
That directory's NOTICE.md (SHA-256
6d489df5910b0a5869b2d452af489cb9a813813379489c7ad641ced09621cc1f)
identifies the same model digest, describes it as unmodified, and states
MIT OR Apache-2.0 licensing for the third-party WASM/model assets it distributes.
This is evidence of that distributor's statement, not independent verification
of the model owner's license or permission to redistribute it.

The cached Fluxer notice also describes its separate WASM and worklet artifacts
and its accompanying license copies include additional Mezon attribution. Those
assets are not the native libDF code embedded here; their broader notice is not
a declaration of Aurora's contents. The native libDF license texts above are
retained verbatim, rather than replaced with that distribution's license copies.
