use crate::{
    core::{CpuTopology, SourceError},
    sources::io_error,
};
use std::{collections::BTreeMap, fs, path::Path};

pub(crate) fn model() -> Result<String, SourceError> {
    let read = |key| fs::read_to_string(format!("/sys/class/dmi/id/{key}")).map_err(io_error);
    Ok(format!(
        "{} {}",
        read("sys_vendor").unwrap_or_default().trim(),
        read("product_name")?.trim()
    ))
}

pub(crate) fn topology() -> Result<CpuTopology, SourceError> {
    let base = Path::new("/sys/devices/system/cpu");
    let online = fs::read_to_string(base.join("online")).map_err(io_error)?;
    collect(online.trim(), |cpu, key| {
        fs::read_to_string(base.join(format!("cpu{cpu}/topology/{key}")))
            .map_err(io_error)?
            .trim()
            .parse::<usize>()
            .map_err(|_| SourceError::Unavailable)
    })
}

fn collect(
    online: &str,
    read: impl Fn(usize, &str) -> Result<usize, SourceError>,
) -> Result<CpuTopology, SourceError> {
    let parse = |id: &str| id.parse::<usize>().map_err(|_| SourceError::Unavailable);
    let mut cores = BTreeMap::new();
    for range in online.split(',') {
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        let (first, last) = (parse(first)?, parse(last)?);
        if first > last {
            return Err(SourceError::Unavailable);
        }
        for cpu in first..=last {
            let socket = read(cpu, "physical_package_id")?;
            let core = read(cpu, "core_id")?;
            cores
                .entry((socket, core))
                .or_insert_with(Vec::new)
                .push(cpu);
        }
    }
    let mut sockets = CpuTopology::new();
    for ((socket, _), cpus) in cores {
        sockets.entry(socket).or_default().push(cpus);
    }
    Ok(sockets)
}

#[test]
fn online_threads_group_by_socket_and_core() {
    let ids = |cpu, key: &str| Ok(if key == "core_id" { cpu % 2 } else { cpu / 4 });
    let sockets = collect("0-2,4,6", ids).unwrap();
    assert_eq!(sockets[&0], [vec![0, 2], vec![1]]);
    assert_eq!(sockets[&1], [vec![4, 6]]);
    assert!(collect("4-2", ids).is_err());
    assert_eq!(
        collect("0", |_, _| Err(SourceError::Denied)),
        Err(SourceError::Denied)
    );
}
