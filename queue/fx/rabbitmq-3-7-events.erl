%% The dead letters of earlier days: `wget` of this image cannot post JSON.
{ok, C} = amqp_connection:start({amqp_params_direct, none, none, <<"/">>, node(), none, []}),
{ok, Ch} = amqp_connection:open_channel(C),
[begin
    Properties = {'P_basic', undefined, undefined, [], 2, undefined, undefined, undefined, undefined,
                  iolist_to_binary(["fxold-", integer_to_list(N)]), undefined, undefined, undefined, undefined, undefined},
    amqp_channel:cast(Ch, {'basic.publish', 0, <<>>, <<"iii.__fn_queue::fxold::dlq.queue">>, false, false}, {amqp_msg, Properties, <<"1">>})
end || N <- lists:seq(1, 5)],
%% Somebody deletes the exchange of a queue that the worker defined.
Queue = rabbit_misc:r(<<"/">>, queue, <<"iii.__fn_queue::fxq.queue">>),
Until = fun(Is) -> (fun Again() -> case Is() of true -> ok; _ -> timer:sleep(1), Again() end end)() end,
spawn(fun() ->
    Until(fun() -> case rabbit_amqqueue:lookup(Queue) of
        {ok, Q} -> rabbit_amqqueue:info(Q, [consumers]) =:= [{consumers, 1}]; _ -> false end end),
    amqp_channel:call(Ch, {'exchange.delete', 0, <<"iii.__fn_queue::fxq">>, false, false})
end),
ok.
