use std::{cmp::max, vec};

use crate::{
    actions::swaps::swap::{Adjusted, Executable, New, SwapQuote},
    core::Contract,
    rujira::get_mid_price,
};
use cosmwasm_schema::cw_serde;
use cosmwasm_std::{
    to_json_binary, Addr, Coin, CosmosMsg, Decimal, Deps, Env, StdError, StdResult, Uint128,
};
use rujira_rs::fin::{ConfigResponse, ExecuteMsg, QueryMsg, SimulationResponse, SwapRequest};

#[cw_serde]
pub struct FinRoute {
    pub pair_address: Addr,
}

impl FinRoute {
    pub fn validate(&self, deps: Deps, route: &SwapQuote<New>) -> StdResult<()> {
        let pair = deps
            .querier
            .query_wasm_smart::<ConfigResponse>(self.pair_address.clone(), &QueryMsg::Config {})?;

        let denoms = [pair.denoms.base(), pair.denoms.quote()];

        if !denoms.contains(&route.swap_amount.denom.as_str()) {
            return Err(StdError::generic_err(format!(
                "Pair at {} does not support swapping from {}",
                self.pair_address, route.swap_amount.denom
            )));
        }

        if !denoms.contains(&route.minimum_receive_amount.denom.as_str()) {
            return Err(StdError::generic_err(format!(
                "Pair at {} does not support swapping into {}",
                self.pair_address, route.minimum_receive_amount.denom
            )));
        }

        Ok(())
    }

    pub fn get_expected_amount_out(
        &self,
        deps: Deps,
        quote: &SwapQuote<New>,
    ) -> StdResult<Uint128> {
        let simulation = deps.querier.query_wasm_smart::<SimulationResponse>(
            &self.pair_address,
            &QueryMsg::Simulate(quote.swap_amount.clone()),
        )?;

        Ok(simulation.returned)
    }

    pub fn validate_adjusted(
        self,
        deps: Deps,
        _env: &Env,
        route: SwapQuote<Adjusted>,
    ) -> StdResult<SwapQuote<Executable>> {
        if route.swap_amount.amount.is_zero() {
            return Err(StdError::generic_err(
                "Swap amount after adjustment is zero".to_string(),
            ));
        }

        let simulation_response = deps.querier.query_wasm_smart::<SimulationResponse>(
            &self.pair_address,
            &QueryMsg::Simulate(route.swap_amount.clone()),
        )?;

        let expected_amount_out = Coin::new(
            simulation_response.returned,
            route.minimum_receive_amount.denom.clone(),
        );

        // FIN rejects swaps that consume the offer without returning anything.
        if expected_amount_out.amount.is_zero() {
            return Err(StdError::generic_err(
                "Expected amount out is zero".to_string(),
            ));
        }

        if expected_amount_out.amount < route.minimum_receive_amount.amount {
            return Err(StdError::generic_err(format!(
                "Expected amount out {} for swapping {} is less than minimum receive amount {}",
                expected_amount_out.amount,
                route.swap_amount.amount,
                route.minimum_receive_amount.amount
            )));
        }

        let mid_price = get_mid_price(deps, &self.pair_address)?;

        let pair = deps
            .querier
            .query_wasm_smart::<ConfigResponse>(&self.pair_address, &QueryMsg::Config {})?;

        let spot_price = if route.swap_amount.denom == pair.denoms.base() {
            Decimal::one() / mid_price
        } else {
            mid_price
        };

        let optimal_return_amount = max(
            expected_amount_out.amount,
            route
                .swap_amount
                .amount
                .mul_floor(Decimal::one() / spot_price),
        );

        let slippage_bps = Uint128::new(10_000).mul_ceil(
            Decimal::one()
                .checked_sub(Decimal::from_ratio(
                    expected_amount_out.amount,
                    optimal_return_amount,
                ))
                .unwrap_or(Decimal::one()),
        );

        if slippage_bps.gt(&Uint128::new(route.maximum_slippage_bps as u128)) {
            return Err(StdError::generic_err(format!(
                "Slippage of {} bps exceeds maximum allowed of {} bps",
                slippage_bps, route.maximum_slippage_bps
            )));
        }

        Ok(SwapQuote {
            swap_amount: route.swap_amount,
            minimum_receive_amount: route.minimum_receive_amount,
            maximum_slippage_bps: route.maximum_slippage_bps,
            adjustment: route.adjustment,
            route: route.route,
            destination: route.destination,
            state: Executable {
                expected_amount_out,
            },
        })
    }

    pub fn execute(
        &self,
        _deps: Deps,
        _env: &Env,
        swap_amount: &Coin,
        minimum_receive_amount: &Coin,
    ) -> StdResult<CosmosMsg> {
        let swap_msg = Contract(self.pair_address.clone()).call(
            to_json_binary(&ExecuteMsg::Swap(SwapRequest::Min {
                min_return: minimum_receive_amount.amount,
                to: None,
                callback: None,
            }))?,
            vec![swap_amount.clone()],
        );

        Ok(swap_msg)
    }
}

#[cfg(test)]
mod tests {
    use cosmwasm_std::{
        testing::{mock_dependencies, mock_env},
        to_json_binary, Addr, Coin, ContractResult, SystemResult, Uint128,
    };
    use rujira_rs::fin::SimulationResponse;

    use crate::actions::swaps::{
        fin::FinRoute,
        swap::{Adjusted, SwapAmountAdjustment, SwapQuote, SwapRoute},
    };

    #[test]
    fn test_validate_adjusted_with_zero_expected_amount_out_fails() {
        let mut deps = mock_dependencies();
        let env = mock_env();

        let route = FinRoute {
            pair_address: Addr::unchecked("pair_address"),
        };

        deps.querier.update_wasm(|_| {
            SystemResult::Ok(ContractResult::Ok(
                to_json_binary(&SimulationResponse {
                    returned: Uint128::zero(),
                    fee: Uint128::zero(),
                })
                .unwrap(),
            ))
        });

        let result = route.clone().validate_adjusted(
            deps.as_ref(),
            &env,
            SwapQuote {
                swap_amount: Coin::new(1u128, "rune"),
                // A zero minimum would otherwise let a zero return through.
                minimum_receive_amount: Coin::new(0u128, "x/ruji"),
                maximum_slippage_bps: 10_000,
                adjustment: SwapAmountAdjustment::Fixed,
                route: SwapRoute::Fin(route),
                destination: env.contract.address.clone(),
                state: Adjusted,
            },
        );

        assert_eq!(
            result.unwrap_err().to_string(),
            "Generic error: Expected amount out is zero"
        );
    }
}
