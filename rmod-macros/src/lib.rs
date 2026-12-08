/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use proc_macro::TokenStream;
use quote::quote;
use syn::{FnArg, ItemFn, Pat, parse_macro_input};

#[proc_macro_attribute]
pub fn fuse_handler(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);

    let vis = &input.vis;
    let sig = &input.sig;
    let body = &input.block;
    let name = &sig.ident;
    let attrs = &input.attrs;

    // Preserve the user's parameter identifier (defaulting to `ctx` if omitted or non-ident)
    let param_pat = match sig.inputs.first() {
        Some(FnArg::Typed(pat_type)) => match &*pat_type.pat {
            Pat::Ident(pat_ident) => quote! { #pat_ident },
            _ => quote! { ctx },
        },
        _ => quote! { ctx },
    };

    let expanded = quote! {
        #(#attrs)*
        #vis fn #name(#param_pat: &mut ::rmod::fuse::FuseRContext) -> ::rmod::fuse::BoxFuture<'_, ::rmod::fuse::FuseResult> {
            Box::pin(async move #body)
        }
    };

    TokenStream::from(expanded)
}
