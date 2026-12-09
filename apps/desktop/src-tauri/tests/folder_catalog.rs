#![cfg(feature = "cloud")]

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use antiburn_desktop::folder_catalog::{
    CatalogStatus, Folder, FolderAccess, FolderCatalog, FolderId, FolderRoots, inspect_folder,
};

fn temporary_home() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    (temp, home)
}

fn roots(home: &Path) -> FolderRoots {
    FolderRoots {
        home: Some(home.to_owned()),
        ..Default::default()
    }
}

fn git_directory(git: &Path, bare: bool) {
    fs::create_dir_all(git.join("objects")).unwrap();
    fs::create_dir(git.join("refs")).unwrap();
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(git.join("config"), format!("[core]\n\tbare = {bare}\n")).unwrap();
}

fn linked_checkout(checkout: &Path, git: &Path) {
    let registration = git.join("worktrees/linked");
    fs::create_dir_all(&registration).unwrap();
    fs::create_dir_all(checkout).unwrap();
    let marker = checkout.join(".git");
    fs::write(&marker, format!("gitdir: {}\n", registration.display())).unwrap();
    fs::write(
        registration.join("gitdir"),
        format!("{}\n", marker.display()),
    )
    .unwrap();
    fs::write(registration.join("commondir"), "../../\n").unwrap();
    fs::write(registration.join("HEAD"), "ref: refs/heads/main\n").unwrap();
}

async fn finish(mut catalog: FolderCatalog) -> (BTreeMap<FolderId, Folder>, Vec<FolderId>) {
    let mut folders = BTreeMap::new();
    let mut parents = Vec::new();
    for _ in 0..2048 {
        let page = catalog.next_page().await.unwrap();
        parents.extend(page.suggestion_ids);
        folders.extend(page.folders.into_iter().map(|row| (row.id.clone(), row)));
        if page.status != CatalogStatus::More {
            return (folders, parents);
        }
    }
    panic!("folder catalog did not finish")
}

#[tokio::test]
async fn only_verified_direct_checkouts_qualify_a_parent() {
    let (_temp, home) = temporary_home();
    let work = home.join("dev");
    let checkout = work.join("repo");
    git_directory(&checkout.join(".git"), false);
    let linked = work.join("linked");
    linked_checkout(&linked, &checkout.join(".git"));
    git_directory(&work.join("bare"), true);
    git_directory(&work.join("falsely-nested-bare/.git"), true);
    fs::create_dir_all(work.join("broken/.git")).unwrap();
    fs::create_dir_all(work.join("plain-folder")).unwrap();
    git_directory(&home.join("code/team/app/.git"), false);
    git_directory(&home.join("IdeaProjects/target/build-output/.git"), false);
    git_directory(&home.join("checkout-at-home/.git"), false);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&work, work.join("loop")).unwrap();

    let (folders, parents) = finish(FolderCatalog::new(
        roots(&home),
        [home.join("checkout-at-home")],
    ))
    .await;
    assert_eq!(parents.len(), 1);
    assert_eq!(folders.len(), 3);
    assert_eq!(folders[&parents[0]].path, work);
    for path in [checkout, linked] {
        let child = folders.values().find(|folder| folder.path == path).unwrap();
        assert_eq!(child.parent_id.as_ref(), parents.first());
    }
}

#[tokio::test]
async fn recorded_cwd_suggests_the_nearest_checkouts_immediate_parent() {
    let (_temp, home) = temporary_home();
    let team = home.join("custom/team");
    let app = team.join("app");
    let cwd = app.join("src");
    git_directory(&app.join(".git"), false);
    fs::create_dir(&cwd).unwrap();
    let (folders, parents) = finish(FolderCatalog::new(roots(&home), [cwd.clone(), cwd])).await;
    assert_eq!(parents.len(), 1);
    assert_eq!(folders.len(), 2);
    assert_eq!(folders[&parents[0]].path, team);
    assert!(folders.values().any(|folder| folder.path == app));
}

#[tokio::test]
async fn ghq_walk_checks_the_host_owner_repo_layout_only() {
    let (_temp, home) = temporary_home();
    let ghq = home.join("checkout-store");
    let owner = ghq.join("example.test/org");
    git_directory(&owner.join("repo/.git"), false);
    git_directory(&owner.join("a/b/too-deep/.git"), false);
    let (folders, parents) = finish(FolderCatalog::new(
        FolderRoots {
            ghq_roots: vec![ghq],
            ..roots(&home)
        },
        [],
    ))
    .await;
    assert_eq!(parents.len(), 1);
    assert_eq!(folders.len(), 2);
    assert_eq!(folders[&parents[0]].path, owner);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn protected_folders_and_worktree_targets_stay_out_of_suggestions() {
    let (_temp, home) = temporary_home();
    let documents = home.join("Localized Documents");
    let protected_checkout = documents.join("GitHub/repo");
    git_directory(&protected_checkout.join(".git"), false);
    git_directory(&home.join("Documents/team/app/.git"), false);
    linked_checkout(&home.join("dev/linked"), &protected_checkout.join(".git"));
    let (folders, parents) = finish(FolderCatalog::new(
        FolderRoots {
            documents: Some(documents.clone()),
            protected: vec![("Documents", documents.clone())],
            ghq_roots: vec![documents.clone()],
            ..roots(&home)
        },
        [protected_checkout, home.join("Documents/team/app")],
    ))
    .await;
    assert!(parents.is_empty());
    assert!(folders.is_empty());
}

#[tokio::test]
async fn replacement_at_the_approved_path_cannot_match_the_saved_id() {
    let (_temp, home) = temporary_home();
    let checked = home.join("approved");
    fs::create_dir(&checked).unwrap();
    let grants = HashSet::new();
    let original = inspect_folder(&checked, &grants).await;
    assert_eq!(original.access, FolderAccess::Ready);
    fs::write(checked.join("not-a-rename"), "").unwrap();
    assert_eq!(inspect_folder(&checked, &grants).await.id, original.id);

    fs::rename(&checked, home.join("moved")).unwrap();
    assert_eq!(
        inspect_folder(&checked, &grants).await.access,
        FolderAccess::Missing
    );
    fs::create_dir(&checked).unwrap();
    let replacement = inspect_folder(&checked, &grants).await;
    assert_eq!(replacement.access, FolderAccess::Ready);
    assert_eq!(replacement.path, original.path);
    assert_ne!(replacement.id, original.id);
}

#[cfg(unix)]
#[tokio::test]
async fn inspect_folder_does_not_follow_user_supplied_symlinks() {
    let (_temp, home) = temporary_home();
    let project = home.join("project");
    let alias = home.join("alias");
    fs::create_dir(&project).unwrap();
    std::os::unix::fs::symlink(&project, &alias).unwrap();
    let grants = HashSet::new();
    let folder = inspect_folder(&alias, &grants).await;
    let verified = inspect_folder(&project, &grants).await;
    assert_ne!(folder.access, FolderAccess::Ready);
    assert_ne!(folder.id, verified.id);
}
