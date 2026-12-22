use super::*;
use std::fs;

#[test]
fn shell_files_copy_as_a_batch_without_mutating_sources_or_unapproved_destinations()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    // SAFETY: all native objects are released before the test STA.
    unsafe {
        OleInitialize(None)?;
    }
    let _apartment = dialog::DialogApartment;
    // Shell data objects expand short paths such as RUNNER~1 in the CI temp directory.
    let temporary = crate::canonical_shell_path(&std::env::temp_dir())?;
    let root = temporary.join(format!("towavue-clipboard-{}", std::process::id()));
    fs::create_dir(&root)?;
    let folder = root.join("out");
    fs::create_dir(&folder)?;
    let file = root.join("雪 1.PNG");
    let target = folder.join("雪 1.PNG");
    fs::write(&file, b"first")?;
    {
        let second = folder.join("second.png");
        fs::write(&second, b"second")?;
        let files = [second.clone(), file.clone()];
        let data = selection_data(&files)?;
        assert!(description::write_copy_effect(&data));
        assert_eq!(read(&data).expect("mixed-folder Shell selection"), files);
        let sheet = crate::shell::property_selection(&files)?;
        // Properties consumes Shell IDList Array, independently of CF_HDROP.
        // SAFETY: the array and its source live on this test STA.
        unsafe {
            use windows::Win32::UI::Shell::{
                IShellItemArray, SHCreateShellItemArrayFromDataObject,
            };
            let array: IShellItemArray = SHCreateShellItemArrayFromDataObject(&sheet)?;
            assert_eq!(array.GetCount()?, 2);
            for (i, path) in files.iter().enumerate() {
                let item = array.GetItemAt(i as u32)?;
                assert_eq!(item.Compare(&file_item(path)?, 0)?, 0);
            }
        }
        drop(sheet);
        drop(data);
        fs::remove_file(second)?;
    }
    let paths = std::slice::from_ref(&file);
    {
        let data = file_data(&file)?;
        assert!(description::write_copy_effect(&data));
        assert_eq!(read(&data).expect("file data"), paths);
        assert!(description::write_value(
            &data,
            CFSTR_PREFERREDDROPEFFECT,
            5u32
        ));
        assert_eq!(read(&data).expect("copy with optional link"), paths);
        assert!(description::write_value(
            &data,
            CFSTR_PREFERREDDROPEFFECT,
            2u32
        ));
        assert!(matches!(read(&data), Err(Outcome::Cut)));
    }
    let no_prompt = |_: &[(PathBuf, PathBuf)]| -> Result<bool> { panic!("unexpected prompt") };
    assert!(matches!(
        paste::copy(
            &[
                file.clone(),
                folder.clone(),
                root.join("missing.jpg"),
                root.join("note.txt")
            ],
            &folder,
            &[],
            || true,
            no_prompt
        ),
        Outcome::Unsupported(3)
    ));
    assert!(matches!(
        paste::copy(paths, &folder, &[], || false, no_prompt),
        Outcome::Changed
    ));
    assert!(!target.exists());
    let result = paste::copy(paths, &folder, &[], || true, no_prompt);
    assert!(
        matches!(&result,Outcome::Pasted(r) if r.copied==std::slice::from_ref(&target)),
        "{result:?}"
    );
    assert_eq!(fs::read(&target)?, b"first");
    for suffix in [" - Copy", " - Copy (2)"] {
        let result = paste::copy(paths, &root, &[], || true, no_prompt);
        assert!(
            matches!(&result,Outcome::Pasted(r) if r.copied.len()==1),
            "{result:?}"
        );
        assert_eq!(fs::read(root.join(format!("雪 1{suffix}.PNG")))?, b"first");
    }
    fs::write(&target, b"existing")?;
    assert!(
        matches!(paste::copy(paths,&folder,std::slice::from_ref(&target),||true,no_prompt),Outcome::Pasted(r) if r.skipped==1)
    );
    assert!(
        matches!(paste::copy(paths,&folder,&[],||true,|_|Ok(false)),Outcome::Pasted(r) if r.skipped==1)
    );
    assert_eq!(fs::read(&target)?, b"existing");
    assert!(
        matches!(paste::copy(paths,&folder,&[],||true,|pairs|{fs::write(&pairs[0].1,b"changed after prompt").expect("race"); Ok(true)}),Outcome::Pasted(r) if r.failed==1)
    );
    assert_eq!(fs::read(&target)?, b"changed after prompt");
    assert!(
        matches!(paste::copy(paths,&folder,&[],||true,|_|Ok(true)),Outcome::Pasted(r) if r.copied.len()==1)
    );
    assert_eq!(fs::read(&target)?, b"first");
    assert_eq!(fs::read(&file)?, b"first");
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    let second = root.join("another.wav");
    fs::write(&second, b"second")?;
    let batch = [file.clone(), second.clone()];
    let result = paste::copy(&batch, &folder, &[], || true, |_| Ok(false));
    assert!(
        matches!(result,Outcome::Pasted(r) if r.copied.len()==1 && r.skipped==1 && r.failed==0)
    );
    assert_eq!(fs::read(folder.join("another.wav"))?, b"second");
    let third = root.join("third.png");
    fs::write(&third, b"third")?;
    let mut prompts = 0;
    let result = paste::copy(
        &[file, second.clone(), third],
        &folder,
        &[],
        || true,
        |pairs| {
            prompts += 1;
            assert_eq!(pairs.len(), 2);
            Ok(false)
        },
    );
    assert_eq!(prompts, 1);
    assert!(
        matches!(result,Outcome::Pasted(r) if r.copied.len()==1 && r.skipped==2 && r.failed==0)
    );
    assert_eq!(fs::read(second)?, b"second");
    fs::remove_dir_all(root)?;
    Ok(())
}
