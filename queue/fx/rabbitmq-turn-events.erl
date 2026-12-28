%% A job of another publisher puts back all dead letters of a queue that stands still. It has the turn
%% there, and no end.
V = <<"/">>,
{ok, C} = amqp_connection:start({amqp_params_direct, none, none, V, node(), none, []}),
{ok, Ch} = amqp_connection:open_channel(C),
Busy = <<"iii.__fn_queue::fxbusy::dlq.queue">>, Jobs = <<"iii.__fn_queue::fxjobs.queue">>,
Find = fun(Name) -> rabbit_amqqueue:lookup(rabbit_misc:r(V, queue, Name)) end,
Publish = fun(Key, Headers, Body) ->
    Properties = {'P_basic', <<"application/json">>, undefined, Headers, 2, undefined, undefined, undefined, undefined,
                  <<"fx-1">>, undefined, undefined, undefined, undefined, undefined},
    amqp_channel:cast(Ch, {'basic.publish', 0, <<>>, Key, false, false}, {amqp_msg, Properties, Body})
end,
Until = fun(Is) -> (fun Again() -> case Is() of true -> ok; _ -> timer:sleep(1), Again() end end)() end,
amqp_channel:call(Ch, {'queue.declare', 0, Busy, false, true, false, false, false, []}),
Publish(Busy, [], <<"1">>),
{ok, Q} = Find(Busy), Until(fun() -> rabbit_amqqueue:info(Q, [messages_ready]) =:= [{messages_ready, 1}] end),
sys:suspend(amqqueue:get_pid(Q)),
spawn(fun() ->
    Until(fun() -> case Find(Jobs) of {ok, J} -> rabbit_amqqueue:info(J, [consumers]) =:= [{consumers, 1}]; _ -> false end end),
    Publish(Jobs, [{<<"function_id">>, longstr, <<"queue::redrive">>}], <<"{\"queue\":\"__fn_queue::fxbusy\"}">>)
end),
ok.
