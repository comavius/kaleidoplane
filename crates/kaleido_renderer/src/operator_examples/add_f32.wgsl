@group(0) @binding(0) var<storage, read> left: f32;
@group(0) @binding(1) var<storage, read> right: f32;
@group(0) @binding(2) var<storage, read_write> output: f32;

@compute @workgroup_size(1)
fn main() {
    output = left + right;
}
