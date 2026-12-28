// Imported before the SDK: it copies every call's input and output into the
// engine's traces unless this is set, and here both can be a secret's value.
process.env.III_DISABLE_TRACE_PAYLOADS = '1';
