//! Version checks the module needs beyond ngx's own (`nginx1_21_1`, `nginx1_25_1`): the nginx version comes from
//! nginx-sys (`DEP_NGINX_VERSION_NUMBER`, a direct dependency for this reason). Older distributions ship old nginx
//! (EL8 1.14, Ubuntu 22.04 1.18, EL9 1.20, Debian 12 1.22).
fn main() {
    const CHECKS: &[(u64, &str)] = &[
        // ngx_table_elt_t.next (headers linked by name)
        (1_023_000, "nginx1_23_0"),
    ];
    for (_, name) in CHECKS {
        println!("cargo::rustc-check-cfg=cfg({name})");
    }
    println!("cargo::rerun-if-env-changed=DEP_NGINX_VERSION_NUMBER");
    if let Ok(v) = std::env::var("DEP_NGINX_VERSION_NUMBER") {
        let v: u64 = v.trim().parse().unwrap_or(0);
        for (min, name) in CHECKS {
            if v >= *min {
                println!("cargo::rustc-cfg={name}");
            }
        }
    }
}
