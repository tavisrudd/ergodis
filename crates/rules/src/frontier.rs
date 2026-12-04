//! Immutable variable-to-product incidence in contiguous CSR storage.

use ergodis_contract::composition_graph::ProductRule;

#[derive(Debug)]
pub(crate) struct Users {
    offsets: Box<[u32]>,
    rules: Box<[u32]>,
}

impl Users {
    pub(crate) fn new(variables: usize, products: &[ProductRule]) -> Self {
        let mut offsets = vec![0u32; variables + 1];
        for product in products {
            offsets[product.left as usize + 1] += 1;
            if product.right != product.left {
                offsets[product.right as usize + 1] += 1;
            }
        }
        for i in 1..offsets.len() {
            offsets[i] += offsets[i - 1];
        }
        let mut rules = vec![0; offsets[variables] as usize];
        let mut cursor = offsets[..variables].to_vec();
        for (index, product) in products.iter().enumerate() {
            let left = product.left as usize;
            rules[cursor[left] as usize] = index as u32;
            cursor[left] += 1;
            if product.right != product.left {
                let right = product.right as usize;
                rules[cursor[right] as usize] = index as u32;
                cursor[right] += 1;
            }
        }
        Self {
            offsets: offsets.into_boxed_slice(),
            rules: rules.into_boxed_slice(),
        }
    }

    pub(crate) fn of(&self, variable: u32) -> &[u32] {
        let i = variable as usize;
        &self.rules[self.offsets[i] as usize..self.offsets[i + 1] as usize]
    }
}
