%% What an operator and other clients do with the queues of the worker while it uses them.
V = <<"/">>,
{ok, C} = amqp_connection:start({amqp_params_direct, none, none, V, node(), none, []}),
{ok, Ch} = amqp_connection:open_channel(C),
Main = fun(Name) -> <<"iii.__fn_queue::", Name/binary, ".queue">> end,
Retry = fun(Name) -> <<"iii.__fn_queue::", Name/binary, "::retry.queue">> end,
Find = fun(Queue) -> rabbit_amqqueue:lookup(rabbit_misc:r(V, queue, Queue)) end,
Info = fun(Queue, Key) -> case Find(Queue) of {ok, Q} -> try [{_, N}] = rabbit_amqqueue:info(Q, [Key]), N catch _:_ -> 0 end; _ -> 0 end end,
Until = fun(Is) -> (fun Again() -> case Is() of true -> ok; _ -> timer:sleep(1), Again() end end)() end,
Out = fun(Name, N) -> Until(fun() -> Info(Main(Name), messages_unacknowledged) >= N end) end,
%% The queue goes, and comes again as the worker declares it.
Again = fun(Name) ->
    amqp_channel:call(Ch, {'queue.delete', 0, Main(Name), false, false, false}),
    Dlx = <<"iii.__fn_queue::", Name/binary, "::dlq">>,
    amqp_channel:call(Ch, {'queue.declare', 0, Main(Name), false, true, false, false, false, [{<<"x-dead-letter-exchange">>, longstr, Dlx}]}),
    amqp_channel:call(Ch, {'queue.bind', 0, Main(Name), <<"iii.__fn_queue::", Name/binary>>, Name, false, []})
end,
Channel = fun(Name) -> {ok, Q} = Find(Main(Name)), [One | _] = rabbit_amqqueue:consumers(Q), element(1, One) end,

%% Dead-letter queues that stand still: a job that looks at one waits.
Still = fun(Name) ->
    Queue = <<"iii.__fn_queue::", Name/binary, "::dlq.queue">>,
    amqp_channel:call(Ch, {'queue.declare', 0, Queue, false, true, false, false, false, []}),
    {ok, Q} = Find(Queue), sys:suspend(amqqueue:get_pid(Q)), fun() -> sys:resume(amqqueue:get_pid(Q)) end
end,
Go = Still(<<"fxstill">>), Still(<<"fxstuck">>),
%% Jobs that are out while their queue is made again.
[spawn(fun() -> Out(Name, 1), timer:sleep(50), Again(Name), timer:sleep(300), Then() end)
 || {Name, Then} <- [{<<"fxgone">>, fun() -> ok end}, {<<"fxdone">>, Go}, {<<"fxfails">>, fun() -> ok end}]],
%% The retry queue answers late, and the queue is made again before it does.
spawn(fun() ->
    Until(fun() -> Info(Main(<<"fxslow">>), consumers) >= 1 end), {ok, Q} = Find(Retry(<<"fxslow">>)), sys:suspend(amqqueue:get_pid(Q)),
    Out(<<"fxslow">>, 1), timer:sleep(50), Again(<<"fxslow">>), timer:sleep(200), sys:resume(amqqueue:get_pid(Q))
end),
%% The retry queue takes no job, until it does.
spawn(fun() -> Out(<<"fxnoretry">>, 1), timer:sleep(200), rabbit_policy:delete(V, <<"fx-no-retry">>, <<"guest">>) end),
%% The broker closes the channel while a retry waits for its answer: somebody acknowledged on it what is not there.
spawn(fun() ->
    Out(<<"fxclosed">>, 1), {ok, Q} = Find(Retry(<<"fxclosed">>)), sys:suspend(amqqueue:get_pid(Q)),
    Ours = Channel(<<"fxclosed">>), Until(fun() -> [{_, N}] = rabbit_channel:info(Ours, [messages_unconfirmed]), N >= 1 end),
    rabbit_channel:do(Ours, {'basic.ack', 999999, false}), timer:sleep(100), sys:resume(amqqueue:get_pid(Q))
end),
%% The connection breaks, without a reset, while the worker waits for the end of the consumer of a queue that changes.
spawn(fun() ->
    Out(<<"fxstops">>, 1), Out(<<"fxback">>, 2), Ours = Channel(<<"fxstops">>),
    [{_, Connection}] = rabbit_channel:info(Ours, [connection]), sys:suspend(Ours),
    Until(fun() -> {_, Waits} = process_info(Ours, messages), binary:match(term_to_binary(Waits), <<"basic.cancel">>) =/= nomatch end),
    [inet:setopts(Socket, [{linger, {false, 0}}]) || Socket <- element(2, process_info(Connection, links)), is_port(Socket)],
    exit(Connection, kill), sys:resume(Ours)
end),
%% The channel of the consumers stands still for longer than the worker waits for the end of one.
spawn(fun() ->
    Until(fun() -> Info(Main(<<"fxlate">>), consumers) >= 1 end), Ours = Channel(<<"fxlate">>),
    timer:sleep(200), sys:suspend(Ours), timer:sleep(7000), sys:resume(Ours)
end),
%% Jobs of another publisher: with all that a job can say of itself, with other types for the same names, and with no JSON.
spawn(fun() ->
    Until(fun() -> Info(Main(<<"fxodd">>), consumers) >= 1 end),
    Publish = fun(Id, Headers, Body) ->
        Properties = {'P_basic', <<"application/json">>, undefined, Headers, 2, 3, undefined, undefined, undefined, Id, undefined, undefined, undefined, undefined, undefined},
        amqp_channel:cast(Ch, {'basic.publish', 0, <<>>, Main(<<"fxodd">>), false, false}, {amqp_msg, Properties, Body})
    end,
    Trace = <<"00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01">>, Topic = <<"{\"topic\":\"\"}">>,
    Publish(<<"fx-odd-1">>, [{<<"function_id">>, longstr, <<"engine::queue::topic_stats">>}, {<<"traceparent">>, longstr, Trace},
        {<<"baggage">>, longstr, <<"shop=1">>}, {<<"namespace">>, longstr, <<"other">>}, {<<"x-attempt">>, longstr, <<"none">>}], Topic),
    Publish(<<"fx-odd-2">>, [{Name, long, 1} || Name <- [<<"function_id">>, <<"traceparent">>, <<"baggage">>, <<"namespace">>]], Topic),
    Publish(<<"fx-odd-3">>, [], <<"no JSON">>)
end),
ok.
