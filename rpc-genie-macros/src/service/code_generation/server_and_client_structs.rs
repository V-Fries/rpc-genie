use proc_macro2::TokenStream;
use quote::quote;
use syn::{Field, Fields, GenericArgument, Ident, ItemStruct, PathArguments, Type, parse_quote};

use crate::{Service, service::SubService};

impl Service {
    /// Creates the final code for the Server and Client
    pub fn server_and_clients_structs(&self) -> TokenStream {
        let server_state = self.create_final_struct(
            &self.server,
            quote!(rpc_genie::Server),
            quote!(ClientStubArcHandle),
            quote!(ClientStubWeakHandle),
        );
        let client_state = self.create_final_struct(
            &self.client,
            quote!(rpc_genie::Client),
            quote!(ServerStubArcHandle),
            quote!(ServerStubWeakHandle),
        );

        quote! {
            #server_state
            #client_state
        }
    }

    fn create_final_struct(
        &self,
        item_struct: &ItemStruct,
        trait_to_implement: TokenStream,
        opposite_stub_arc_handle_type_name: TokenStream,
        opposite_stub_weak_handle_type_name: TokenStream,
    ) -> TokenStream {
        let struct_definition =
            self.struct_definition(item_struct, opposite_stub_weak_handle_type_name);

        let struct_ident = &item_struct.ident;

        quote! {
            #struct_definition

            impl<Stream> rpc_genie::State for #struct_ident<Stream>
            where
                Stream: Send + 'static,
            {}

            impl<Stream> #trait_to_implement<Stream> for #struct_ident<Stream>
            where
                Stream: Send + 'static,
            {
                type #opposite_stub_arc_handle_type_name =
                    #opposite_stub_arc_handle_type_name<Stream>;
            }
        }
    }

    fn struct_definition(
        &self,
        ItemStruct {
            attrs,
            vis,
            struct_token,
            ident,
            generics: _,
            fields,
            semi_token,
        }: &ItemStruct,
        opposite_stub_weak_handle_type_name: TokenStream,
    ) -> TokenStream {
        let fields =
            self.generate_struct_fields(ident, fields, opposite_stub_weak_handle_type_name);

        quote! {
            #(#attrs)*
            #vis #struct_token #ident<Stream>
            where
                Stream: Send,
            {
                #fields
            }#semi_token
        }
    }

    fn generate_struct_fields(
        &self,
        struct_ident: &Ident,
        fields: &Fields,
        opposite_stub_weak_handle_type_name: TokenStream,
    ) -> TokenStream {
        let sub_services_fields = self.sub_services.iter().map(
            |SubService {
                 pub_keyword,
                 name,
                 colon,
                 path,
             }| {
                quote! {
                    // We always add #[allow(unused)] to sub services state fields as the user
                    // may never want to access the state directly from the parent
                    // (The sub-service request handler has a ref to it's state, so the compiler
                    // won't be able to see that the value is used unless it is used directly in
                    // the parent)
                    // #[allow(unused)]
                    #pub_keyword #name #colon std::sync::Arc<#path::#struct_ident<Stream>>
                }
            },
        );

        let mut contains_topic_field = false;

        let fields = fields.iter().cloned().map(|field| {
            let (field, is_topic_field) =
                Self::rewrite_topic_field(field, &opposite_stub_weak_handle_type_name);
            contains_topic_field |= is_topic_field;
            field
        });

        let mut fields = quote! {
            #(#fields,)*
            #(#sub_services_fields,)*
        };

        if self.sub_services.is_empty() && !contains_topic_field {
            fields = quote! {
                #fields
                pub _stream:
                    std::marker::PhantomData<fn() -> Stream>,
            };
        }

        fields
    }

    fn rewrite_topic_field(
        mut field: Field,
        opposite_stub_weak_handle_type_name: &TokenStream,
    ) -> (Field, bool) {
        if let Type::Path(type_path) = &field.ty {
            if type_path.path.is_ident("Topic") {
                field.ty = parse_quote! {
                    rpc_genie::Topic<#opposite_stub_weak_handle_type_name<Stream>>
                };
                return (field, true);
            }

            if type_path.path.segments.len() == 1
                && type_path.path.segments[0].ident == "FilteredTopic"
            {
                let Some(segment) = type_path.path.segments.last() else {
                    return (field, false);
                };
                let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
                    return (field, false);
                };
                if arguments.args.len() != 1 {
                    return (field, false);
                }
                let Some(GenericArgument::Type(filter_type)) = arguments.args.first() else {
                    return (field, false);
                };
                let filter_type = filter_type.clone();

                field.ty = parse_quote! {
                    rpc_genie::FilteredTopic<
                        #filter_type,
                        #opposite_stub_weak_handle_type_name<Stream>
                    >
                };
                return (field, true);
            }
        }

        (field, false)
    }
}
