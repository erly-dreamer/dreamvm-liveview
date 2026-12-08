//! Opt-in native codecs for the same atom-keyed record and tagged enum shapes.

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use syn::{Attribute, FieldsNamed, Type};

pub(super) fn enabled(attrs: &[Attribute], name: &str) -> syn::Result<bool> {
    let mut enabled = false;
    for attr in attrs.iter().filter(|attr| attr.path().is_ident(name)) {
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident("beam_codec") {
                return Err(meta.error("expected `beam_codec` on the type"));
            }
            if enabled {
                return Err(meta.error("duplicate `beam_codec` option"));
            }
            enabled = true;
            Ok(())
        })?;
    }
    Ok(enabled)
}

fn option(ty: &Type) -> bool {
    let Type::Path(path) = ty else { return false };
    let mut parts = path
        .path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string());
    match parts.next().as_deref() {
        Some("Option") => parts.next().is_none(),
        Some("std" | "core") => {
            parts.next().as_deref() == Some("option") && parts.next().as_deref() == Some("Option")
        }
        _ => false,
    }
}

pub(super) fn map_encode(
    fields: &FieldsNamed,
    keys: &[String],
    values: &[TokenStream],
) -> TokenStream {
    if keys.is_empty() {
        return quote!(__sink.write_map_pairs(&[]));
    }
    let count = keys.len();
    let writes = fields
        .named
        .iter()
        .zip(keys)
        .zip(values)
        .map(|((field, key), value)| {
            let write = quote! {
                static KEY: __lv_codec::CachedAtomKey = __lv_codec::CachedAtomKey::new(#key);
                __pairs[__len] = (
                    __sink.intern_cached_atom(&KEY)?,
                    __lv_codec::Encode::encode_beam(__value, __sink)?,
                );
                __len += 1;
            };
            if option(&field.ty) {
                quote!(if let ::core::option::Option::Some(__value) = #value { #write })
            } else {
                quote!({ let __value = #value; #write })
            }
        });
    quote!({
        let mut __pairs = [(__lv_codec::RawWord::NIL, __lv_codec::RawWord::NIL); #count];
        let mut __len = 0;
        #(#writes)*
        __sink.write_map_pairs(&__pairs[..__len])
    })
}

pub(super) fn map_decode(
    fields: &FieldsNamed,
    keys: &[String],
    constructor: TokenStream,
) -> TokenStream {
    let reads = fields.named.iter().zip(keys).map(|(field, key)| {
        let name = field.ident.as_ref().expect("named field");
        let ty = &field.ty;
        let absent = if option(ty) {
            quote!(::core::option::Option::None)
        } else {
            quote!(return ::core::result::Result::Err(__lv_codec::DecodeError::MissingField { field: #key }))
        };
        quote! {
            #name: {
                static KEY: __lv_codec::CachedAtomKey = __lv_codec::CachedAtomKey::new(#key);
                static CACHE: __lv_codec::FlatMapFieldCache = __lv_codec::FlatMapFieldCache::new();
                match __dec.get_cached_map_field(__word, &KEY, &CACHE)? {
                    ::core::option::Option::Some(__field) =>
                        <#ty as __lv_codec::Decode<'__source>>::decode_beam(__dec, __field)
                            .map_err(|__err| __dec.record_field_err(#key, __field, __err))?,
                    ::core::option::Option::None => #absent,
                }
            }
        }
    });
    quote!({
        __dec.ensure_map(__word)?;
        ::core::result::Result::Ok(#constructor { #(#reads),* })
    })
}

pub(super) fn record(name: &Ident, fields: &FieldsNamed, keys: &[String]) -> TokenStream {
    let values = fields
        .named
        .iter()
        .map(|field| {
            let name = field.ident.as_ref().expect("named field");
            quote!(&self.#name)
        })
        .collect::<Vec<_>>();
    implement(
        name,
        map_encode(fields, keys, &values),
        map_decode(fields, keys, quote!(Self)),
    )
}

#[derive(Default)]
pub(super) struct Enum {
    encode: Vec<TokenStream>,
    decode: Vec<TokenStream>,
}

impl Enum {
    pub(super) fn variant(
        &mut self,
        tag: &str,
        variant: &Ident,
        record: Option<(&FieldsNamed, &[String])>,
    ) {
        let atom = quote!({
            static TAG: __lv_codec::CachedAtomKey = __lv_codec::CachedAtomKey::new(#tag);
            __sink.intern_cached_atom(&TAG)?
        });
        if let Some((fields, keys)) = record {
            let names = fields
                .named
                .iter()
                .map(|field| field.ident.as_ref().expect("named field"));
            let names = names.collect::<Vec<_>>();
            let bindings = (0..names.len())
                .map(|i| format_ident!("__value_{i}"))
                .collect::<Vec<_>>();
            let values = bindings.iter().map(|v| quote!(#v)).collect::<Vec<_>>();
            let encode = map_encode(fields, keys, &values);
            let decode = map_decode(fields, keys, quote!(Self::#variant));
            self.encode.push(quote! {
                Self::#variant { #(#names: #bindings),* } => {
                    let __tag = #atom;
                    let __map = #encode?;
                    __sink.write_tuple(&[__tag, __map])
                }
            });
            self.decode.push(quote! {
                (#tag, ::core::option::Option::Some(__word)) => #decode
            });
        } else {
            self.encode.push(quote! {
                Self::#variant => ::core::result::Result::Ok(#atom)
            });
            self.decode.push(quote! {
                (#tag, ::core::option::Option::None) => ::core::result::Result::Ok(Self::#variant)
            });
        }
    }

    pub(super) fn implement(self, name: &Ident) -> TokenStream {
        let Self { encode, decode } = self;
        let encode = if encode.is_empty() {
            quote!(match *self {})
        } else {
            quote!(match self { #(#encode,)* })
        };
        let decode = quote! {
            let (__tag, __record) = if __dec.read().tuple_arity(__word) == ::core::option::Option::Some(2) {
                let __tag_word = __dec.read().tuple_element_1based(__word, 1)
                    .ok_or(__lv_codec::INVALID_TAGGED_RECORD)?;
                (<__lv_codec::Atom as __lv_codec::Decode>::decode_beam(__dec, __tag_word)?, __dec.read().tuple_element_1based(__word, 2))
            } else {
                (<__lv_codec::Atom as __lv_codec::Decode>::decode_beam(__dec, __word)?, ::core::option::Option::None)
            };
            match (__tag.as_str(), __record) {
                #(#decode,)*
                _ => ::core::result::Result::Err(__lv_codec::INVALID_TAGGED_RECORD),
            }
        };
        implement(name, encode, decode)
    }
}

fn implement(name: &Ident, encode: TokenStream, decode: TokenStream) -> TokenStream {
    quote! {
        const _: () = {
            use ::dreamvm_liveview::__private::beam_codec as __lv_codec;

            impl __lv_codec::Encode for #name {
                fn encode_beam<__Sink: __lv_codec::TermSink>(
                    &self, __sink: &mut __Sink,
                ) -> ::core::result::Result<__lv_codec::RawWord, __lv_codec::EncodeError> {
                    #encode
                }
            }

            impl<'__source> __lv_codec::Decode<'__source> for #name {
                fn decode_beam<'__turn>(
                    __dec: &__lv_codec::TurnDecoder<'__source, '__turn>,
                    __word: __lv_codec::BrandWord<'__turn>,
                ) -> ::core::result::Result<Self, __lv_codec::DecodeError> {
                    #decode
                }
            }
        };
    }
}
