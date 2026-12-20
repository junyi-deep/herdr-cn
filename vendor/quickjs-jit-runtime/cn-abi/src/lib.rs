//! Use the target ABI without changing the JIT compiler or its C interfaces.
#![no_std]

pub use upstream::*;

#[cfg(windows)]
pub mod qjs {
    pub use upstream::qjs::*;

    // MSVC uses signed C enums. The JIT consumes these nonnegative constants
    // as uint32_t, just like the bundled bindings. Keep signed status codes intact.
    pub type JSJitHelperId = u32;
    pub type JSJitExitKind = u32;
    // quickjs.h defines this sentinel as UINT32_MAX, omitted by MSVC bindgen.
    pub const JS_JIT_SLOT_NONE: u32 = u32::MAX;

    macro_rules! unsigned_constants {
        ($($name:ident,)*) => {$(
            #[allow(non_upper_case_globals)]
            pub const $name: u32 = {
                let value = upstream::qjs::$name as i64;
                assert!(value >= 0 && value <= u32::MAX as i64);
                value as u32
            };
        )*};
    }

    unsigned_constants! {
        JSJitArrayMode_JS_JIT_ARRAY_MODE_FLOAT64,
        JSJitArrayMode_JS_JIT_ARRAY_MODE_INT32,
        JSJitCompareOp_JS_JIT_COMPARE_EQ,
        JSJitCompareOp_JS_JIT_COMPARE_GT,
        JSJitCompareOp_JS_JIT_COMPARE_GTE,
        JSJitCompareOp_JS_JIT_COMPARE_LT,
        JSJitCompareOp_JS_JIT_COMPARE_LTE,
        JSJitCompareOp_JS_JIT_COMPARE_NEQ,
        JSJitCompareOp_JS_JIT_COMPARE_STRICT_EQ,
        JSJitCompareOp_JS_JIT_COMPARE_STRICT_NEQ,
        JSJitExitKind_JS_JIT_EXIT_DEOPT,
        JSJitExitKind_JS_JIT_EXIT_DONE,
        JSJitExitKind_JS_JIT_EXIT_EXCEPTION,
        JSJitExitKind_JS_JIT_EXIT_INTERRUPT,
        JSJitExitKind_JS_JIT_EXIT_RETRY_INTERPRETER,
        JSJitFeedbackKind_JS_JIT_FEEDBACK_ARRAY,
        JSJitFeedbackKind_JS_JIT_FEEDBACK_BINARY,
        JSJitFeedbackKind_JS_JIT_FEEDBACK_BRANCH,
        JSJitFeedbackKind_JS_JIT_FEEDBACK_CALL,
        JSJitFeedbackKind_JS_JIT_FEEDBACK_CONVERSION,
        JSJitFeedbackKind_JS_JIT_FEEDBACK_PROPERTY,
        JSJitFeedbackKind_JS_JIT_FEEDBACK_RETURN,
        JSJitFeedbackType_JS_JIT_FEEDBACK_BOOL,
        JSJitFeedbackType_JS_JIT_FEEDBACK_FLOAT64,
        JSJitFeedbackType_JS_JIT_FEEDBACK_INT32,
        JSJitFeedbackType_JS_JIT_FEEDBACK_NULL,
        JSJitFeedbackType_JS_JIT_FEEDBACK_OBJECT,
        JSJitFeedbackType_JS_JIT_FEEDBACK_STRING,
        JSJitFeedbackType_JS_JIT_FEEDBACK_UNDEFINED,
        JSJitHelperABIType_JS_JIT_HELPER_ABI_FRAME,
        JSJitHelperABIType_JS_JIT_HELPER_ABI_STATUS,
        JSJitHelperABIType_JS_JIT_HELPER_ABI_U32,
        JSJitHelperId_JS_JIT_HELPER_ADD_SLOW,
        JSJitHelperId_JS_JIT_HELPER_ATOM_VALUE,
        JSJitHelperId_JS_JIT_HELPER_BINARY_ARITH_SLOW,
        JSJitHelperId_JS_JIT_HELPER_CALL,
        JSJitHelperId_JS_JIT_HELPER_CALL_CONSTRUCTOR,
        JSJitHelperId_JS_JIT_HELPER_CLOSE_LOC,
        JSJitHelperId_JS_JIT_HELPER_COMPARE_SLOW,
        JSJitHelperId_JS_JIT_HELPER_DUP,
        JSJitHelperId_JS_JIT_HELPER_FCLOSURE,
        JSJitHelperId_JS_JIT_HELPER_FREE,
        JSJitHelperId_JS_JIT_HELPER_GENERIC_OP,
        JSJitHelperId_JS_JIT_HELPER_GET_ELEMENT,
        JSJitHelperId_JS_JIT_HELPER_GET_GLOBAL,
        JSJitHelperId_JS_JIT_HELPER_GET_PROPERTY,
        JSJitHelperId_JS_JIT_HELPER_GET_VAR_REF,
        JSJitHelperId_JS_JIT_HELPER_ITERATOR_OP,
        JSJitHelperId_JS_JIT_HELPER_MATERIALIZE_OWNER,
        JSJitHelperId_JS_JIT_HELPER_NEW_ARRAY,
        JSJitHelperId_JS_JIT_HELPER_NEW_OBJECT,
        JSJitHelperId_JS_JIT_HELPER_POLL,
        JSJitHelperId_JS_JIT_HELPER_PUT_VAR_REF,
        JSJitHelperId_JS_JIT_HELPER_REGEXP,
        JSJitHelperId_JS_JIT_HELPER_RESOLVE_CONST,
        JSJitHelperId_JS_JIT_HELPER_SET_ELEMENT,
        JSJitHelperId_JS_JIT_HELPER_SET_NAME,
        JSJitHelperId_JS_JIT_HELPER_SET_PROPERTY,
        JSJitHelperId_JS_JIT_HELPER_TO_BOOL,
        JSJitHelperId_JS_JIT_HELPER_TO_NUMERIC,
        JSJitHelperId_JS_JIT_HELPER_TO_PROPKEY,
        JSJitHelperId_JS_JIT_HELPER_UNARY_ARITH_SLOW,
        JSJitHotKind_JS_JIT_HOT_CALL,
        JSJitHotKind_JS_JIT_HOT_LOOP,
        JSJitOwnerSourceKind_JS_JIT_OWNER_SOURCE_ARGUMENT,
        JSJitOwnerSourceKind_JS_JIT_OWNER_SOURCE_LOCAL,
        JSJitValueType_JS_JIT_VALUE_BIGINT,
        JSJitValueType_JS_JIT_VALUE_BOOL,
        JSJitValueType_JS_JIT_VALUE_FLOAT64,
        JSJitValueType_JS_JIT_VALUE_INT32,
        JSJitValueType_JS_JIT_VALUE_NULL,
        JSJitValueType_JS_JIT_VALUE_OBJECT,
        JSJitValueType_JS_JIT_VALUE_STRING,
        JSJitValueType_JS_JIT_VALUE_SYMBOL,
        JSJitValueType_JS_JIT_VALUE_UNDEFINED,
        JSJitVarRefMode_JS_JIT_VAR_REF_CHECK,
        JSJitVarRefMode_JS_JIT_VAR_REF_CHECK_INIT,
        JSJitVarRefMode_JS_JIT_VAR_REF_PLAIN,
        JS_ATOM_empty_string,
        JS_ATOM_length,
        JS_JIT_HELPER_ALLOCATING,
        JS_JIT_HELPER_FINALIZING,
        JS_JIT_HELPER_REENTRANT,
        JS_JIT_HELPER_THROWING,
    }
}
