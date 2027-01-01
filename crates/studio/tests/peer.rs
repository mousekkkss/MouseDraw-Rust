//! Keep only the four synthetic LAN roles in the test executable that
//! is temporarily transferred to an offline test device.
#![cfg(feature = "peer-trial")]

mod lan {
    pub mod tests {
        pub mod process {
            #[test]
            #[ignore = "controlled replica only"]
            fn replica() {
                mousedraw_studio::synthetic_peer::replica()
            }

            #[test]
            #[ignore = "isolated native process controller"]
            fn separate_host() {
                mousedraw_studio::synthetic_peer::separate_host()
            }

            mod direct {
                #[test]
                #[ignore = "controlled source only"]
                fn source_peer() {
                    mousedraw_studio::synthetic_peer::source_peer()
                }

                #[test]
                #[ignore = "isolated native process controller"]
                fn receive_direct() {
                    mousedraw_studio::synthetic_peer::receive_direct()
                }
            }
        }
    }
}
