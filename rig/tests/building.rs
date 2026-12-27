//! Making a mesh, tangents and moving it with a bone, without any files.

use trove_rig::Kind;
use trove_rig::matrix::Matrix4;
use trove_rig::mesh::builder::{Corner, MeshBuilder, Tolerances};
use trove_rig::rows::Column;

fn columns() -> Vec<Column> {
    vec![
        Column::new("Position", Kind::F32, 3),
        Column::new("BoneWeights", Kind::UnitU8, 4),
        Column::new("BoneIndices", Kind::U8, 4),
        Column::new("Normal", Kind::F32, 3),
        Column::new("Tangent", Kind::F32, 3),
        Column::new("Binormal", Kind::F32, 3),
        Column::new("TextureCoordinates0", Kind::F32, 2),
    ]
}

fn square(mirrored: bool) -> MeshBuilder {
    let mut builder = MeshBuilder::new(columns(), &Tolerances::default());
    let places = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let corners = places.map(|[x, y]| Corner {
        point: builder.point([x, y, 0.0], &[(0, 1.0), (1, 2.0)]).unwrap(),
        normal: [0.0, 0.0, 1.0],
        others: vec![[if mirrored { -x } else { x }, y, 0.0, 0.0]],
        ..Default::default()
    });
    builder.polygon(0, &corners).unwrap();
    builder
}

#[test]
fn shares_corners() {
    let (vertices, topology) = square(false).finish(0);
    assert_eq!(vertices.rows.len(), 4);
    assert_eq!(topology.indices, [0, 2, 3, 0, 1, 2]);
    assert_eq!(topology.neighbors, [6, 1, 2, 4, 5, 0]);
    assert_eq!(topology.polygons, [0, 1, 2, 3]);
    let weights = vertices.rows.integers::<4>("BoneIndices").unwrap();
    assert_eq!(weights[0], [1, 0, 1, 1]);
}

#[test]
fn finds_tangents() {
    for (mirrored, x) in [(false, -1.0), (true, 1.0)] {
        let mut builder = square(mirrored);
        builder.find_tangents(Some(0.25), 0.25);
        let (vertices, _) = builder.finish(0);
        assert_eq!(vertices.rows.len(), 4);
        for tangent in vertices.rows.floats::<3>("Tangent").unwrap() {
            assert_eq!(tangent, [x, 0.0, 0.0]);
        }
    }
}

#[test]
fn moves_with_bones() {
    let (mut vertices, _) = square(false).finish(0);
    let moved = |x: f32| -> Matrix4 {
        let mut matrix = [0.0; 16];
        [0, 5, 10, 15].iter().for_each(|&i| matrix[i] = 1.0);
        matrix[12] = x;
        matrix
    };
    vertices
        .rows
        .pose_vertices(&[moved(3.0), moved(3.0)])
        .unwrap();
    let positions = vertices.rows.floats::<3>("Position").unwrap();
    assert_eq!(positions[1], [4.0, 0.0, 0.0]);
    assert!(vertices.rows.pose_vertices(&[moved(1.0)]).is_err());
}
