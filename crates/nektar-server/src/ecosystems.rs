//! The languages packages are installed for, and the package managers that install them: what
//! each differs in, in one table each. For a new one the compiler asks here, and where its code
//! differs: how its manifests are filtered (manifests/), how its packages are counted
//! (packages.rs), and what the model is told of them (turns/tools/install.rs).
//!
//! What it doesn't ask for: a language's place in [`Language::ALL`], the other names a model may
//! give it (turns/tools/install.rs), the registries it reaches (fetch.rs, fetch_proxy.rs), and
//! the sandbox's own scripts (deploy/sandbox).

/// What the language of a set of packages is: each its own set, in its own folder of the
/// sandbox's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Node,
    Deno,
    Python,
}

/// What the languages differ in.
pub struct Ecosystem {
    /// as the step and the tool name it
    pub name: &'static str,
    /// as the model is told of it
    pub title: &'static str,
    /// its set's folder: in the conversation's, and in what an install leaves
    pub folder: &'static str,
    /// where the sandbox has its set
    pub path: &'static str,
    /// the manifests looked for in a project's folder, in this order
    pub manifests: &'static [&'static str],
}

impl Language {
    /// Every one, in the order the tool offers them, and a folder is searched for a manifest.
    pub const ALL: [Language; 3] = [Language::Node, Language::Deno, Language::Python];

    pub const fn ecosystem(self) -> Ecosystem {
        match self {
            Language::Node => Ecosystem {
                name: "node",
                title: "Node",
                folder: "node_modules",
                path: "/work/node_modules",
                manifests: &["package.json"],
            },
            Language::Deno => Ecosystem {
                name: "deno",
                title: "Deno",
                folder: "deno",
                path: "/work/deno",
                manifests: &["deno.json", "deno.jsonc"],
            },
            Language::Python => Ecosystem {
                name: "python",
                title: "Python",
                folder: "python",
                path: "/work/python-packages",
                manifests: &["pyproject.toml", "requirements.txt"],
            },
        }
    }
}

/// What installs: each a package manager, and what it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installer {
    /// `package.json` with `package-lock.json`
    Npm,
    /// `package.json`, with `pnpm-lock.yaml` or no lockfile
    Pnpm,
    /// `package.json` with `yarn.lock`, through corepack
    Yarn,
    /// `package.json` with `bun.lock`
    Bun,
    /// `deno.json`, and a `package.json` beside it
    Deno,
    /// `requirements.txt`, or `pyproject.toml` with `uv.lock`
    Uv,
}

/// What the package managers differ in.
struct Manager {
    /// as the step names it, and nektar-fetch
    name: &'static str,
    language: Language,
    /// the folders of the download cache it writes to, as nektar-fetch names them
    caches: &'static [&'static str],
}

impl Installer {
    const fn manager(self) -> Manager {
        let (name, language, caches): (_, _, &'static [&'static str]) = match self {
            Installer::Npm => ("npm", Language::Node, &["npm"]),
            Installer::Pnpm => ("pnpm", Language::Node, &["pnpm"]),
            Installer::Yarn => ("yarn", Language::Node, &["yarn"]),
            Installer::Bun => ("bun", Language::Node, &["bun"]),
            // its downloads are what it installs, in the out folder
            Installer::Deno => ("deno", Language::Deno, &[]),
            Installer::Uv => ("uv", Language::Python, &["uv"]),
        };
        Manager {
            name,
            language,
            caches,
        }
    }

    pub fn as_str(self) -> &'static str {
        self.manager().name
    }

    /// The language it installs for.
    pub fn language(self) -> Language {
        self.manager().language
    }

    pub fn caches(self) -> &'static [&'static str] {
        self.manager().caches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_language_has_a_folder_a_place_and_manifests_of_its_own() {
        let of = |part: fn(Ecosystem) -> &'static str| Language::ALL.map(|l| part(l.ecosystem()));
        // the folders are on the disk of who installed packages before
        assert_eq!(of(|e| e.folder), ["node_modules", "deno", "python"]);
        assert_eq!(of(|e| e.name), ["node", "deno", "python"]);
        // and nektar-run has these on the paths of what it runs
        assert_eq!(
            of(|e| e.path),
            ["/work/node_modules", "/work/deno", "/work/python-packages"]
        );
        let manifests: Vec<&str> = Language::ALL
            .iter()
            .flat_map(|l| l.ecosystem().manifests)
            .copied()
            .collect();
        assert_eq!(
            manifests,
            [
                "package.json",
                "deno.json",
                "deno.jsonc",
                "pyproject.toml",
                "requirements.txt"
            ]
        );
    }

    #[test]
    fn each_package_manager_installs_for_its_language_with_a_cache_of_its_own() {
        for (installer, name, language, caches) in [
            (Installer::Npm, "npm", Language::Node, &["npm"][..]),
            (Installer::Pnpm, "pnpm", Language::Node, &["pnpm"]),
            (Installer::Yarn, "yarn", Language::Node, &["yarn"]),
            (Installer::Bun, "bun", Language::Node, &["bun"]),
            (Installer::Deno, "deno", Language::Deno, &[]),
            (Installer::Uv, "uv", Language::Python, &["uv"]),
        ] {
            assert_eq!(installer.as_str(), name);
            assert_eq!(installer.language(), language, "{name}");
            assert_eq!(installer.caches(), caches, "{name}");
        }
    }
}
