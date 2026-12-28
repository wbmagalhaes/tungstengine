use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Attribute, Data, DataEnum, DeriveInput, Error, Field, Fields, Index, Result};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Steady,
    Smooth,
    Predict,
    Skip,
}

pub fn derive(input: &DeriveInput) -> Result<TokenStream> {
    match &input.data {
        Data::Struct(data) => derive_struct(input, &data.fields),
        Data::Enum(data) => derive_enum(input, data),
        Data::Union(_) => Err(Error::new_spanned(
            &input.ident,
            "Multiplayer does not work on unions",
        )),
    }
}

fn mode(attrs: &[Attribute]) -> Result<(Mode, bool)> {
    let (mut mode, mut save) = (Mode::Steady, false);
    for attr in attrs.iter().filter(|a| a.path().is_ident("net")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("save") {
                save = true;
                return Ok(());
            }
            let next = if meta.path.is_ident("smooth") {
                Mode::Smooth
            } else if meta.path.is_ident("predict") {
                Mode::Predict
            } else if meta.path.is_ident("skip") {
                Mode::Skip
            } else {
                return Err(
                    meta.error("unknown option; expected `smooth`, `predict`, `skip` or `save`")
                );
            };
            if mode != Mode::Steady {
                return Err(meta.error("a field takes only one of `smooth`, `predict` and `skip`"));
            }
            mode = next;
            Ok(())
        })?;
        if save && mode == Mode::Skip {
            return Err(Error::new_spanned(
                attr,
                "a skipped field never reaches the server, so it cannot be saved",
            ));
        }
    }
    Ok((mode, save))
}

fn saves_all(input: &DeriveInput) -> Result<bool> {
    let (mode, save) = mode(&input.attrs)?;
    if mode != Mode::Steady {
        return Err(Error::new_spanned(
            &input.ident,
            "only #[net(save)] works on a whole type",
        ));
    }
    Ok(save)
}

fn label(index: usize, field: &Field) -> String {
    let (member, ty) = (member(index, field), &field.ty);
    let text = quote! { #member: #ty }.to_string();
    text.split_whitespace().collect()
}

fn member(index: usize, field: &Field) -> TokenStream {
    match &field.ident {
        Some(ident) => quote! { #ident },
        None => {
            let index = Index::from(index);
            quote! { #index }
        }
    }
}

fn shape(input: &DeriveInput) -> String {
    let (name, data) = (&input.ident, &input.data);
    match data {
        Data::Struct(data) => {
            let fields = data.fields.iter();
            quote! { #name { #(#fields,)* } }
        }
        Data::Enum(data) => {
            let variants = data.variants.iter();
            quote! { #name { #(#variants,)* } }
        }
        Data::Union(_) => quote! { #name },
    }
    .to_string()
}

fn nested(depth: usize) -> TokenStream {
    let steps = std::iter::repeat_n(quote! { .1 }, depth);
    quote! { #(#steps)* }
}

fn derive_struct(input: &DeriveInput, fields: &Fields) -> Result<TokenStream> {
    let name = &input.ident;
    let shape = shape(input);
    let saves_all = saves_all(input)?;
    let (mut labels, mut smooth_labels) = (Vec::new(), Vec::new());
    let (mut saved, mut blanks) = (Vec::new(), Vec::new());
    let mut smooth_saved = false;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let mut writes = Vec::new();
    let mut reads = Vec::new();
    let mut builds = Vec::new();
    let mut steady = Vec::new();
    let mut smooth = Vec::new();
    let mut predictions = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let member = member(index, field);
        let (mode, save) = mode(&field.attrs)?;
        let save = save || saves_all;
        if mode == Mode::Skip {
            let local = quote! { #member: ::std::default::Default::default() };
            reads.push(local.clone());
            builds.push(local);
            continue;
        }
        writes.push(quote! { ::tungstengine::net::NetValue::write(&self.#member, w); });
        reads.push(quote! { #member: ::tungstengine::net::NetValue::read(r)? });
        match mode {
            Mode::Smooth | Mode::Predict => {
                let rest = nested(smooth.len());
                if mode == Mode::Predict {
                    predictions.push(quote! {
                        self.#member = foresight.guess(shown #rest.0, |seen| seen #rest.0);
                    });
                }
                builds.push(quote! { #member: smooth #rest.0 });
                smooth.push((member, &field.ty));
                smooth_labels.push(label(index, field));
                smooth_saved |= save;
            }
            _ => {
                let at = steady.len();
                builds.push(quote! { #member: fields.field(#at)? });
                steady.push(member);
                labels.push(label(index, field));
                if save {
                    let (slot, ty) = (at + 1, &field.ty);
                    saved.push(slot);
                    blanks.push(quote! {
                        #slot => ::tungstengine::net::NetValue::write(
                            &<#ty as ::std::default::Default>::default(),
                            w,
                        ),
                    });
                }
            }
        }
    }

    if smooth_saved {
        saved.insert(0, 0);
        let types = smooth.iter().map(|(_, ty)| ty);
        blanks.push(quote! {
            0 => {
                #(::tungstengine::net::NetValue::write(
                    &<#types as ::std::default::Default>::default(),
                    w,
                );)*
            }
        });
    }
    labels.insert(0, smooth_labels.join(","));
    let count = steady.len();
    let predicts = !predictions.is_empty();
    let at = 0..count;
    let write_fields = steady.iter().zip(at.clone()).map(|(member, i)| {
        quote! { #i => ::tungstengine::net::NetValue::write(&self.#member, w), }
    });
    let read_fields = steady.iter().zip(at).map(|(member, i)| {
        quote! { #i => self.#member = ::tungstengine::net::NetValue::read(r)?, }
    });

    let smooth_type = smooth
        .iter()
        .rev()
        .fold(quote! { () }, |rest, (_, ty)| quote! { (#ty, #rest) });
    let smooth_value = smooth
        .iter()
        .rev()
        .fold(quote! { () }, |rest, (member, _)| {
            quote! { (self.#member, #rest) }
        });
    let smooth_value = (!smooth.is_empty()).then_some(smooth_value);
    let blends = smooth.iter().enumerate().map(|(depth, (member, ty))| {
        let rest = nested(depth);
        quote! {
            self.#member =
                <#ty as ::tungstengine::animation::Lerp>::lerp(from #rest.0, to #rest.0, t);
        }
    });

    Ok(quote! {
        #[allow(unused_variables)]
        impl #impl_generics ::tungstengine::net::NetValue for #name #ty_generics #where_clause {
            fn write(&self, w: &mut ::tungstengine::net::BitWriter) {
                #(#writes)*
            }

            fn read(
                r: &mut ::tungstengine::net::BitReader,
            ) -> ::std::result::Result<Self, ::tungstengine::net::NetError> {
                ::std::result::Result::Ok(Self { #(#reads,)* })
            }
        }

        #[allow(unused_variables)]
        impl #impl_generics ::tungstengine::net::Multiplayer for #name #ty_generics #where_clause {
            type Smooth = #smooth_type;

            const FIELDS: usize = #count;

            const SHAPE: &'static str = #shape;

            const PREDICTS: bool = #predicts;

            const SLOTS: &'static [&'static str] = &[#(#labels),*];

            const SAVED: &'static [usize] = &[#(#saved),*];

            fn blank(slot: usize, w: &mut ::tungstengine::net::BitWriter) -> bool {
                match slot {
                    #(#blanks)*
                    _ => return false,
                }
                #[allow(unreachable_code)]
                true
            }

            fn build(
                smooth: &Self::Smooth,
                fields: &::tungstengine::net::Slots,
            ) -> ::std::result::Result<Self, ::tungstengine::net::NetError> {
                ::std::result::Result::Ok(Self { #(#builds,)* })
            }

            fn write_field(&self, field: usize, w: &mut ::tungstengine::net::BitWriter) {
                match field {
                    #(#write_fields)*
                    _ => {}
                }
            }

            fn read_field(
                &mut self,
                field: usize,
                r: &mut ::tungstengine::net::BitReader,
            ) -> ::std::result::Result<(), ::tungstengine::net::NetError> {
                match field {
                    #(#read_fields)*
                    _ => return ::std::result::Result::Err(
                        ::tungstengine::net::NetError::InvalidData,
                    ),
                }
                #[allow(unreachable_code)]
                ::std::result::Result::Ok(())
            }

            fn smooth(&self) -> Self::Smooth {
                #smooth_value
            }

            fn blend(&mut self, from: &Self::Smooth, to: &Self::Smooth, t: f32) {
                #(#blends)*
            }

            fn predict(
                &mut self,
                shown: &Self::Smooth,
                foresight: &::tungstengine::net::Foresight<Self::Smooth>,
            ) {
                #(#predictions)*
            }
        }
    })
}

fn derive_enum(input: &DeriveInput, data: &DataEnum) -> Result<TokenStream> {
    let name = &input.ident;
    let shape = shape(input);
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let saved = saves_all(input)?.then_some(1usize);
    let saved = saved.iter();
    let value: String = shape.split_whitespace().collect();
    if data.variants.is_empty() {
        return Err(Error::new_spanned(
            name,
            "Multiplayer needs an enum with at least one variant",
        ));
    }
    let mut writes = Vec::new();
    let mut reads = Vec::new();
    for (tag, variant) in data.variants.iter().enumerate() {
        let ident = &variant.ident;
        let tag = tag as u64;
        let mut members = Vec::new();
        let mut names = Vec::new();
        for (index, field) in variant.fields.iter().enumerate() {
            if mode(&field.attrs)? != (Mode::Steady, false) {
                return Err(Error::new_spanned(
                    field,
                    "#[net(...)] only works on struct fields",
                ));
            }
            members.push(member(index, field));
            names.push(format_ident!("field_{index}"));
        }
        writes.push(quote! {
            Self::#ident { #(#members: #names,)* } => {
                w.unsigned(#tag);
                #(::tungstengine::net::NetValue::write(#names, w);)*
            }
        });
        reads.push(quote! {
            #tag => Self::#ident { #(#members: ::tungstengine::net::NetValue::read(r)?,)* },
        });
    }

    Ok(quote! {
        impl #impl_generics ::tungstengine::net::NetValue for #name #ty_generics #where_clause {
            fn write(&self, w: &mut ::tungstengine::net::BitWriter) {
                match self { #(#writes)* }
            }

            fn read(
                r: &mut ::tungstengine::net::BitReader,
            ) -> ::std::result::Result<Self, ::tungstengine::net::NetError> {
                ::std::result::Result::Ok(match r.unsigned()? {
                    #(#reads)*
                    _ => return ::std::result::Result::Err(
                        ::tungstengine::net::NetError::InvalidData,
                    ),
                })
            }
        }

        impl #impl_generics ::tungstengine::net::Multiplayer for #name #ty_generics #where_clause {
            type Smooth = ();

            const FIELDS: usize = 1;

            const SHAPE: &'static str = #shape;

            const SLOTS: &'static [&'static str] = &["", #value];

            const SAVED: &'static [usize] = &[#(#saved),*];

            fn build(
                _: &Self::Smooth,
                fields: &::tungstengine::net::Slots,
            ) -> ::std::result::Result<Self, ::tungstengine::net::NetError> {
                fields.field(0)
            }

            fn write_field(&self, field: usize, w: &mut ::tungstengine::net::BitWriter) {
                if field == 0 {
                    ::tungstengine::net::NetValue::write(self, w);
                }
            }

            fn read_field(
                &mut self,
                field: usize,
                r: &mut ::tungstengine::net::BitReader,
            ) -> ::std::result::Result<(), ::tungstengine::net::NetError> {
                if field != 0 {
                    return ::std::result::Result::Err(::tungstengine::net::NetError::InvalidData);
                }
                *self = ::tungstengine::net::NetValue::read(r)?;
                ::std::result::Result::Ok(())
            }

            fn smooth(&self) -> Self::Smooth {}

            fn blend(&mut self, _: &Self::Smooth, _: &Self::Smooth, _: f32) {}
        }
    })
}
