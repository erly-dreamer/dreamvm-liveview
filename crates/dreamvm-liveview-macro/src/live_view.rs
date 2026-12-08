use proc_macro2::TokenStream;
use quote::quote;
use syn::{
    FnArg, GenericArgument, ImplItem, ImplItemFn, ItemImpl, LitStr, PathArguments, ReturnType, Type,
};

#[derive(Default)]
pub(super) struct Args {
    name: Option<LitStr>,
    params: Option<Type>,
    session: Option<Type>,
    connect_params: Option<Type>,
    route_params: Option<Type>,
}

impl Args {
    pub(super) fn parse(&mut self, meta: syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
        if meta.path.is_ident("name") {
            if self.name.is_some() {
                return Err(meta.error("duplicate live_view option"));
            }
            self.name = Some(meta.value()?.parse()?);
            return Ok(());
        }
        let target = match meta.path.get_ident().map(ToString::to_string).as_deref() {
            Some("params") => &mut self.params,
            Some("session") => &mut self.session,
            Some("connect_params") => &mut self.connect_params,
            Some("route_params") => &mut self.route_params,
            _ => return Err(meta.error("unknown live_view option")),
        };
        if target.is_some() {
            return Err(meta.error("duplicate live_view option"));
        }
        *target = Some(meta.value()?.parse()?);
        Ok(())
    }
}

pub(super) fn expand(args: Args, mut item: ItemImpl) -> syn::Result<TokenStream> {
    if item.trait_.is_some()
        || !item.generics.params.is_empty()
        || item.generics.where_clause.is_some()
    {
        return Err(syn::Error::new_spanned(
            &item.self_ty,
            "live_view requires a non-generic inherent impl",
        ));
    }
    let view = &item.self_ty;
    let mut has_name = false;
    let mut event = None;
    let mut info = None;
    // Move trait metadata out of the inherent impl, where associated types are unstable.
    item.items.retain(|member| {
        match member {
            ImplItem::Const(value) if value.ident == "NAME" => {
                has_name = true;
                return true;
            }
            ImplItem::Type(ty) if ty.ident == "Event" => event = Some(ty.clone()),
            ImplItem::Type(ty) if ty.ident == "Info" => info = Some(ty.clone()),
            _ => return true,
        }
        false
    });
    let name = match (has_name, args.name) {
        (true, Some(name)) => {
            return Err(syn::Error::new_spanned(
                name,
                "live_view cannot set both name = \"...\" and const NAME",
            ));
        }
        (true, None) => quote!(const NAME: &'static str = <#view>::NAME;),
        (false, Some(name)) if !name.value().is_empty() => {
            quote!(const NAME: &'static str = #name;)
        }
        _ => {
            return Err(syn::Error::new_spanned(
                view,
                "live_view requires name = \"...\" or const NAME",
            ));
        }
    };

    let method = |name| {
        item.items.iter().find_map(|member| match member {
            ImplItem::Fn(method) if method.sig.ident == name => Some(method),
            _ => None,
        })
    };
    let required = |name| {
        method(name).ok_or_else(|| {
            syn::Error::new_spanned(view, format!("live_view requires a {name} method"))
        })
    };
    let render = required("render")?;
    validate(render, 0, false)?;
    let assigns = assigns_type(render)?;

    let mount = required("mount")?;
    validate(mount, 2, true)?;
    let mut input_types = Vec::new();
    let mut inputs = Vec::new();
    for (ty, payload) in [
        (args.params, quote!(params)),
        (args.session, quote!(session)),
    ] {
        if let Some(ty) = ty {
            inputs.push(quote!(#payload.decode::<#ty>()?));
            input_types.push(quote!(#ty));
        }
    }
    if let Some(ty) = args.connect_params {
        input_types.push(quote!(::core::option::Option<#ty>));
        inputs.push(quote! {
            if ctx.connected() {
                ::core::option::Option::Some(connect_params.decode::<#ty>()?)
            } else {
                ::core::option::Option::None
            }
        });
    }
    let (mount_input, input) = match (&input_types[..], &inputs[..]) {
        ([ty], [expr]) => (quote!(#ty), quote!(#expr)),
        _ => (quote!((#(#input_types),*)), quote!((#(#inputs),*))),
    };
    let (mount_decision, async_mount) = if mount.sig.asyncness.is_some() {
        (
            quote!(::core::result::Result::Ok(::dreamvm_liveview::MountDecision::Continue(#input))),
            quote! {
                async fn mount(input: Self::MountInput, ctx: &mut ::dreamvm_liveview::ViewCtx<'_>)
                    -> ::core::result::Result<::dreamvm_liveview::ViewReady<Self::Assigns>, ::dreamvm_liveview::LiveViewError>
                {
                    <#view>::mount(input, ctx).await.map_err(::core::convert::Into::into)
                }
            },
        )
    } else {
        (
            quote!(<#view>::mount(#input, ctx).map(::dreamvm_liveview::MountDecision::Ready)),
            quote!(),
        )
    };
    let prepare_mount = if let Some(prepare) = method("prepare_mount") {
        validate(prepare, 4, false)?;
        quote!(<#view>::prepare_mount(params, session, connect_params, ctx))
    } else {
        mount_decision
    };

    let (route_input, decode_route) = match args.route_params {
        Some(ty) => (quote!(#ty), quote!(params.decode::<Self::ParamsInput>()?)),
        None => (quote!(()), quote!(())),
    };
    let prepare_params = |body| {
        quote! {
            fn prepare_params(
                params: ::dreamvm_liveview::Payload<'_>,
                route: ::dreamvm_liveview::InternalRoute,
                assigns: Self::Assigns,
                ctx: &mut ::dreamvm_liveview::MountCtx<'_>,
            ) -> ::core::result::Result<::dreamvm_liveview::ParamsDecision<Self::ParamsInput, Self::Assigns>, ::dreamvm_liveview::ViewError> {
                let _ = (&params, &ctx);
                #body
            }
        }
    };
    let mut params_decision = TokenStream::new();
    let mut async_params = TokenStream::new();
    if let Some(handler) = method("handle_params") {
        validate(handler, 4, true)?;
        if handler.sig.asyncness.is_some() {
            params_decision = prepare_params(quote! {
                ::core::result::Result::Ok(::dreamvm_liveview::ParamsDecision::Continue {
                    input: #decode_route, route, assigns,
                })
            });
            async_params = quote! {
                async fn handle_params(
                    input: Self::ParamsInput,
                    route: ::dreamvm_liveview::InternalRoute,
                    assigns: Self::Assigns,
                    ctx: &mut ::dreamvm_liveview::ViewCtx<'_>,
                ) -> ::core::result::Result<::dreamvm_liveview::ViewReady<Self::Assigns>, ::dreamvm_liveview::LiveViewError> {
                    <#view>::handle_params(input, route, assigns, ctx).await.map_err(::core::convert::Into::into)
                }
            };
        } else {
            params_decision = prepare_params(quote! {
                <#view>::handle_params(#decode_route, route, assigns, ctx).map(::dreamvm_liveview::ParamsDecision::Ready)
            });
        }
    }
    if let Some(prepare) = method("prepare_params") {
        validate(prepare, 4, false)?;
        params_decision =
            prepare_params(quote!(<#view>::prepare_params(params, route, assigns, ctx)));
    }

    let event = callback(view, method("handle_event"), event.as_ref(), "Event")?;
    let info = callback(view, method("handle_info"), info.as_ref(), "Info")?;
    let limits = if let Some(limits) = method("limits") {
        validate(limits, 0, false)?;
        quote!(fn limits() -> ::dreamvm_liveview::Limits { <#view>::limits() })
    } else {
        quote!()
    };
    let cfg = item
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("cfg") || a.path().is_ident("cfg_attr"))
        .collect::<Vec<_>>();
    Ok(quote! {
        #item

        #(#cfg)*
        impl ::dreamvm_liveview::LiveView for #view {
            #name
            type Assigns = #assigns;
            type MountInput = #mount_input;
            type ParamsInput = #route_input;

            #event
            #info
            #limits

            fn template() -> &'static ::dreamvm_liveview::Template<Self::Assigns> {
                <#view>::render()
            }

            fn prepare_mount(
                params: ::dreamvm_liveview::Payload<'_>,
                session: ::dreamvm_liveview::Payload<'_>,
                connect_params: ::dreamvm_liveview::Payload<'_>,
                ctx: &mut ::dreamvm_liveview::MountCtx<'_>,
            ) -> ::core::result::Result<::dreamvm_liveview::MountDecision<Self::MountInput, Self::Assigns>, ::dreamvm_liveview::ViewError> {
                let _ = (&params, &session, &connect_params, &ctx);
                #prepare_mount
            }

            #async_mount
            #params_decision
            #async_params
        }

        #(#cfg)*
        ::dreamvm_liveview::register_live_view!(#view);
    })
}

fn validate(method: &ImplItemFn, arity: usize, allow_async: bool) -> syn::Result<()> {
    let sig = &method.sig;
    if sig.receiver().is_some()
        || sig.inputs.len() != arity
        || !sig.generics.params.is_empty()
        || sig.generics.where_clause.is_some()
        || sig.constness.is_some()
        || sig.unsafety.is_some()
        || sig.abi.is_some()
        || sig.variadic.is_some()
        || (!allow_async && sig.asyncness.is_some())
    {
        let kind = if allow_async { "an" } else { "a synchronous" };
        return Err(syn::Error::new_spanned(
            sig,
            format!(
                "live_view {} must be {kind} associated function with {arity} arguments and no generics",
                sig.ident
            ),
        ));
    }
    Ok(())
}

fn assigns_type(render: &ImplItemFn) -> syn::Result<&Type> {
    let output = &render.sig.output;
    if let ReturnType::Type(_, ty) = output
        && let Type::Reference(reference) = ty.as_ref()
        && reference.mutability.is_none()
        && let Type::Path(path) = reference.elem.as_ref()
        && let Some(segment) = path.path.segments.last()
        && segment.ident == "Template"
        && let PathArguments::AngleBracketed(args) = &segment.arguments
        && args.args.len() == 1
        && let Some(GenericArgument::Type(assigns)) = args.args.first()
    {
        return Ok(assigns);
    }
    Err(syn::Error::new_spanned(
        &render.sig,
        "live_view render must return &'static Template<Assigns>",
    ))
}

fn callback(
    view: &Type,
    method: Option<&ImplItemFn>,
    override_type: Option<&syn::ImplItemType>,
    associated: &str,
) -> syn::Result<TokenStream> {
    let name = syn::Ident::new(associated, proc_macro2::Span::call_site());
    let Some(method) = method else {
        let default = syn::Ident::new(&format!("No{associated}"), name.span());
        return Ok(override_type.map_or_else(
            || quote!(type #name = ::dreamvm_liveview::#default;),
            |ty| quote!(#ty),
        ));
    };
    validate(method, 3, true)?;
    let handler = &method.sig.ident;
    if method.sig.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            &method.sig,
            format!("live_view {handler} must be async"),
        ));
    }
    let ty = override_type.map_or_else(
        || {
            let Some(FnArg::Typed(arg)) = method.sig.inputs.first() else {
                unreachable!("validated associated function with three arguments");
            };
            let ty = &arg.ty;
            quote!(type #name = #ty;)
        },
        |ty| quote!(#ty),
    );
    Ok(quote! {
        #ty
        async fn #handler(
            message: Self::#name,
            assigns: Self::Assigns,
            ctx: &mut ::dreamvm_liveview::ViewCtx<'_>,
        ) -> ::core::result::Result<::dreamvm_liveview::ViewReady<Self::Assigns>, ::dreamvm_liveview::LiveViewError> {
            <#view>::#handler(message, assigns, ctx).await.map_err(::core::convert::Into::into)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse::Parser;

    fn options(input: TokenStream) -> syn::Result<Args> {
        let mut args = Args::default();
        syn::meta::parser(|meta| args.parse(meta)).parse2(input)?;
        Ok(args)
    }

    #[test]
    fn invalid_options_are_rejected() {
        for input in [quote!(unknown = String), quote!(name = "one", name = "two")] {
            assert!(options(input).is_err());
        }
    }

    #[test]
    fn diagnostics_require_mount_render_and_associated_signatures() {
        for (item, error) in [
            (quote!(impl Demo {}), "requires a render method"),
            (
                quote!(impl Demo { fn render() -> &'static Template<Page> {} }),
                "requires a mount method",
            ),
            (
                quote!(impl Demo { fn render() -> Template<Page> {} }),
                "render must return &'static Template<Assigns>",
            ),
            (
                quote!(impl Demo {
                    fn render() -> &'static Template<Page> {}
                    fn mount(&self, _: ()) {}
                }),
                "mount must be an associated function with 2 arguments",
            ),
        ] {
            let item = syn::parse2(item).unwrap();
            let args = options(quote!(name = "demo")).unwrap();
            assert!(expand(args, item).unwrap_err().to_string().contains(error));
        }
    }
}
