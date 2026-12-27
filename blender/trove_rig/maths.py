"""Transforms as arrays of 4 by 4 matrices."""

import numpy as np


def rotations(q):
    """From quaternions with w at the end."""
    q = q / np.linalg.norm(q, axis=-1, keepdims=True)
    x, y, z, w = np.moveaxis(q, -1, 0)
    rows = [
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
    ]
    return np.moveaxis(np.array(rows), (0, 1), (-2, -1))


def matrices(positions, orientations, scale_shears):
    positions = np.asarray(positions, float)
    made = np.zeros((*positions.shape[:-1], 4, 4))
    shears = np.asarray(scale_shears, float).reshape(*positions.shape[:-1], 3, 3)
    made[..., :3, :3] = rotations(np.asarray(orientations, float)) @ shears
    made[..., :3, 3] = positions
    made[..., 3, 3] = 1
    return made


def sizes(m):
    return np.linalg.norm(m[..., :3, :3], axis=-2)


def matrix(place):
    return matrices(place["position"], place["orientation"], place["scale_shear"])


def nearest_rotation(m):
    """The rotations closest to 3 by 3 matrices."""
    u, _, v = np.linalg.svd(m)
    u[..., :, 2] *= np.linalg.det(u @ v)[..., None]
    return u @ v


def quaternions(m):
    """Of rotations, with w at the end, each on the side of the one before."""
    m = np.asarray(m, float)
    xx, yy, zz = m[..., 0, 0], m[..., 1, 1], m[..., 2, 2]
    a, b, c = m[..., 2, 1], m[..., 0, 2], m[..., 1, 0]
    d, e, f = m[..., 1, 2], m[..., 2, 0], m[..., 0, 1]
    # One row for each number that could be the largest.
    ways = np.stack(
        [
            np.stack([1 + xx - yy - zz, f + c, b + e, a - d], -1),
            np.stack([f + c, 1 - xx + yy - zz, d + a, b - e], -1),
            np.stack([b + e, d + a, 1 - xx - yy + zz, c - f], -1),
            np.stack([a - d, b - e, c - f, 1 + xx + yy + zz], -1),
        ],
        -2,
    )
    best = np.argmax(np.stack([ways[..., i, i] for i in range(4)], -1), -1)
    q = np.take_along_axis(ways, best[..., None, None], -2)[..., 0, :]
    q = q / np.linalg.norm(q, axis=-1, keepdims=True)
    if q.ndim == 2 and len(q) > 1:
        turns = np.sign(np.sum(q[1:] * q[:-1], -1))
        turns[turns == 0] = 1
        q[1:] *= np.cumprod(turns)[:, None]
    return q


def take_apart(m):
    """Position, orientation, and what is left as scale and shear."""
    turn = nearest_rotation(m[..., :3, :3])
    return m[..., :3, 3], quaternions(turn), np.swapaxes(turn, -1, -2) @ m[..., :3, :3]
